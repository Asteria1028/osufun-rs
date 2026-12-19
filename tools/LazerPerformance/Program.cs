using System.Reflection;
using System.Runtime.Loader;
using System.Text.Json;
using osu.Game.Beatmaps;
using osu.Game.Online.API;
using osu.Game.Rulesets;
using osu.Game.Rulesets.Catch;
using osu.Game.Rulesets.Mania;
using osu.Game.Rulesets.Osu;
using osu.Game.Rulesets.Osu.Difficulty;
using osu.Game.Rulesets.Scoring;
using osu.Game.Rulesets.Taiko;
using osu.Game.Scoring;

// The worker is isolated from the game process. Only a verified .osu file and
// the numerical data for one play are supplied, never the user's database.
internal static class Program
{
    public static int Main(string[] args)
    {
        if (args.Length != 2) return 2;
        string root = Path.GetFullPath(args[0]);
        AssemblyLoadContext.Default.Resolving += (ctx, name) =>
        {
            if (name.Name == null || Path.GetFileName(name.Name) != name.Name) return null;
            string path = Path.Combine(root, name.Name + ".dll");
            return File.Exists(path) ? ctx.LoadFromAssemblyPath(path) : null;
        };
        try
        {
            using var input = JsonDocument.Parse(Console.In.ReadToEnd());
            Console.WriteLine(JsonSerializer.Serialize(Calculate(args[1], input.RootElement)));
            return 0;
        }
        catch (Exception ex)
        {
            Console.Error.WriteLine(ex.GetBaseException().Message);
            return 1;
        }
    }

    static Dictionary<HitResult, int> Counts(JsonElement json)
    {
        var counts = new Dictionary<HitResult, int>();
        foreach (var field in json.EnumerateObject())
            if (Enum.TryParse<HitResult>(field.Name.Replace("_", ""), true, out var result)
                && field.Value.GetInt32() > 0)
                counts[result] = field.Value.GetInt32();
        return counts;
    }

    static object Calculate(string file, JsonElement input)
    {
        Ruleset ruleset = input.GetProperty("ruleset_id").GetInt32() switch
        {
            0 => new OsuRuleset(),
            1 => new TaikoRuleset(),
            2 => new CatchRuleset(),
            3 => new ManiaRuleset(),
            _ => throw new InvalidDataException()
        };
        var map = new FlatWorkingBeatmap(file);
        var apiMods = Newtonsoft.Json.JsonConvert.DeserializeObject<APIMod[]>(input.GetProperty("mods").GetRawText())!;
        var mods = apiMods.Select(m => m.ToMod(ruleset)).ToArray();
        var difficulty = ruleset.CreateDifficultyCalculator(map).Calculate(mods);
        var statistics = Counts(input.GetProperty("statistics"));
        var maximum = Counts(input.GetProperty("maximum_statistics"));
        long? legacy = input.GetProperty("legacy_total_score").ValueKind == JsonValueKind.Number
            ? input.GetProperty("legacy_total_score").GetInt64() : null;
        var score = new ScoreInfo(map.BeatmapInfo, ruleset.RulesetInfo)
        {
            Mods = mods, Statistics = statistics, MaximumStatistics = maximum,
            MaxCombo = input.GetProperty("max_combo").GetInt32(),
            Accuracy = input.GetProperty("accuracy").GetDouble(),
            TotalScore = input.GetProperty("total_score").GetInt64(),
            IsLegacyScore = legacy > 0,
            LegacyTotalScore = legacy > 0 ? legacy : null,
        };
        bool passed = input.GetProperty("passed").GetBoolean();
        var playedDifficulty = difficulty;
        if (!passed)
        {
            // Each standard-mode hit object contributes one final judgement.
            // A failed score has no official PP. Stop at the last judged object.
            if (ruleset is not OsuRuleset) throw new NotSupportedException();
            int judged = statistics.GetValueOrDefault(HitResult.Great)
                         + statistics.GetValueOrDefault(HitResult.Ok)
                         + statistics.GetValueOrDefault(HitResult.Meh)
                         + statistics.GetValueOrDefault(HitResult.Miss);
            var timed = ruleset.CreateDifficultyCalculator(map).CalculateTimed(mods);
            if (judged <= 0 || judged > timed.Count) throw new InvalidDataException("Invalid partial score");
            playedDifficulty = timed[judged - 1].Attributes;
        }
        var actual = ruleset.CreatePerformanceCalculator()!.Calculate(score, playedDifficulty);
        var processor = ruleset.CreateScoreProcessor();
        double BaseScore(Dictionary<HitResult,int> hits) =>
            hits.Where(pair => pair.Key.AffectsAccuracy()).Sum(pair => (double)processor.GetBaseScoreForResult(pair.Key) * pair.Value);
        double possible = BaseScore(maximum);
        if (possible <= 0) throw new InvalidDataException("Missing maximum statistics");
        // The full-combo premise is our own. All resulting states are scored
        // by the same official calculator with the same map and mod settings.
        var rebuilt = new Dictionary<HitResult,int>(maximum);
        if (ruleset is OsuRuleset && passed)
        {
            // Dropping a lazer slider tail costs accuracy but does not break combo.
            // Keep those drops and 100/50s. Repair misses and combo-breaking ticks.
            int ok = statistics.GetValueOrDefault(HitResult.Ok);
            int meh = statistics.GetValueOrDefault(HitResult.Meh);
            rebuilt[HitResult.Great] = maximum[HitResult.Great] - ok - meh;
            rebuilt[HitResult.Ok] = ok;
            rebuilt[HitResult.Meh] = meh;
            if (maximum.ContainsKey(HitResult.SliderTailHit))
                rebuilt[HitResult.SliderTailHit] = statistics.GetValueOrDefault(HitResult.SliderTailHit);
        }
        else if (ruleset is CatchRuleset)
        {
            int tinyMiss = statistics.GetValueOrDefault(HitResult.SmallTickMiss);
            rebuilt[HitResult.SmallTickMiss] = tinyMiss;
            rebuilt[HitResult.SmallTickHit] = Math.Max(0, maximum.GetValueOrDefault(HitResult.SmallTickHit) - tinyMiss);
        }
        else
        {
            var best = ruleset is ManiaRuleset ? HitResult.Perfect : HitResult.Great;
            int n = maximum.GetValueOrDefault(best);
            HitResult[] outcomes = [HitResult.Perfect, HitResult.Great, HitResult.Good, HitResult.Ok, HitResult.Meh];
            int landed = outcomes.Sum(k => statistics.GetValueOrDefault(k));
            if (n < 1 || landed < 1) throw new InvalidDataException("Missing judgement counts");
            int left = n;
            foreach (var key in outcomes.Where(k => k != best))
            {
                int num = Math.Min(left,(int)Math.Round((double)n * statistics.GetValueOrDefault(key) / landed));
                if (num > 0) rebuilt[key] = num;
                left -= num;
            }
            rebuilt[best] = left;
        }
        double Project(Dictionary<HitResult,int> hits)
        {
            score.Accuracy = BaseScore(hits) / possible;
            score.MaxCombo = difficulty.MaxCombo;
            score.Statistics = hits;
            score.LegacyTotalScore = null;
            return ruleset.CreatePerformanceCalculator()!.Calculate(score, difficulty).Total;
        }
        var osu = actual as OsuPerformanceAttributes;
        return new
        {
            version = typeof(Ruleset).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion.Split('+')[0],
            stars = difficulty.StarRating, combo = difficulty.MaxCombo, pp = actual.Total,
            fc = Project(rebuilt), perfect = Project(maximum),
            parts = osu == null ? null : new double[] { osu.Aim, osu.Speed, osu.Reading, osu.Accuracy, osu.Flashlight }
        };
    }
}
