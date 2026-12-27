using System.Reflection;
using System.Text.Json;
using osu.Game.Beatmaps;
using osu.Game.Rulesets.Judgements;
using osu.Game.Rulesets.Mania;
using osu.Game.Rulesets.Mania.Objects;
using osu.Game.Rulesets.Mods;
using osu.Game.Rulesets.Objects;
using osu.Game.Rulesets.Scoring;
using osu.Game.Scoring;

// 原生 mania 谱的逐物件计分。列序、子物件类型和事件数量必须与输入一致。
// 这里不使用成绩数据库，也不接受原局的总分、连击或判定计数。
internal static class ManiaReplayScore
{
    public static object Run(string directory, JsonElement request)
    {
        int count = request.GetProperty("events").GetInt32();
        int objects = request.GetProperty("objects").GetInt32();
        int version = request.GetProperty("version").GetInt32();
        if (request.GetProperty("mania").GetInt32() != 1 || version < 30000016 ||
            count is < 1 or > 48000 || objects is < 1 or > 16000)
            throw new InvalidDataException("Invalid mania event count");

        var rules = new ManiaRuleset();
        using var settings = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(directory, "mods.json")));
        var mods = Program.DecodeMods(rules, settings.RootElement);
        if (mods.Any(m => m is UnknownMod))
            throw new InvalidDataException("Unsupported mania mod");

        var working = new FlatWorkingBeatmap(Path.Combine(directory, "beatmap.osu"));
        if (working.BeatmapInfo.Ruleset.OnlineID != 3)
            throw new InvalidDataException("Native mania map required");
        var beatmap = working.GetPlayableBeatmap(rules.RulesetInfo, mods);
        var notes = beatmap.HitObjects.ToArray();
        if (notes.Length != objects)
            throw new InvalidDataException("Incompatible mania object layout");

        using var processor = rules.CreateScoreProcessor();
        processor.Mods.Value = mods;
        processor.ApplyBeatmap(beatmap);
        foreach (var mod in mods.OfType<IApplicableToScoreProcessor>())
            mod.ApplyToScoreProcessor(processor);
        var context = new ScoreMultiplierContext(working.BeatmapInfo.Difficulty,
            new ScoreInfo(working.BeatmapInfo, rules.RulesetInfo) { TotalScoreVersion = version, Mods = mods });
        double multiplier = rules.CreateScoreMultiplierCalculator(context).CalculateFor(mods);
        if (!double.IsFinite(multiplier) || multiplier <= 0)
            throw new InvalidDataException("Invalid mania multiplier");

        using var input = new BinaryReader(File.OpenRead(Path.Combine(directory, "events.bin")));
        using var output = new BinaryWriter(File.Create(Path.Combine(directory, "scores.bin")));
        var observed = new byte[objects];
        bool holdOff = mods.Any(m => m.Acronym == "HO");
        for (int i = 0; i < count; i++)
        {
            int index = input.ReadInt32();
            byte column = input.ReadByte(), part = input.ReadByte(), grade = input.ReadByte();
            // HO 会把同一时刻原有的单点排在新生成的单点之前。和弦最多 18 列，
            // 只在同一时刻按列重新定位，找不到时让调用方完整回退。
            if (holdOff && (uint)index < notes.Length && notes[index] is ManiaHitObject source && source.Column != column)
            {
                int begin = Math.Max(0, index - 17);
                int end = Math.Min(notes.Length, index + 18);
                index = -1;
                for (int k = begin; k < end; k++)
                {
                    if (notes[k] is ManiaHitObject candidate && candidate.Column == column && candidate.StartTime == source.StartTime)
                    {
                        index = k;
                        break;
                    }
                }
            }
            if ((uint)index >= notes.Length || notes[index] is not ManiaHitObject parent ||
                parent.Column != column || part > 2 || (part == 1 && grade != 5) ||
                (observed[index] & (1 << part)) != 0)
                throw new InvalidDataException("Unexpected mania action");
            observed[index] |= (byte)(1 << part);

            // 零长度长按的子物件顺序可能不同，按类型选取，不按数组下标猜测。
            HitObject target = (parent, part) switch
            {
                (Note n, 0) => n,
                (HoldNote h, 0) => h.NestedHitObjects.OfType<HeadNote>().Single(),
                (HoldNote h, 1) => h.NestedHitObjects.OfType<HoldNoteBody>().Single(),
                (HoldNote h, 2) => h.NestedHitObjects.OfType<TailNote>().Single(),
                _ => throw new InvalidDataException("Invalid mania object type")
            };
            var result = grade switch
            {
                0 => HitResult.Perfect,
                1 => HitResult.Great,
                2 => HitResult.Good,
                3 => HitResult.Ok,
                4 => HitResult.Meh,
                5 when part == 1 => HitResult.ComboBreak,
                5 => HitResult.Miss,
                _ => throw new InvalidDataException("Invalid mania judgement")
            };
            processor.ApplyResult(new JudgementResult(target, target.Judgement) { Type = result });
            output.Write(checked((uint)Math.Round(processor.TotalScoreWithoutMods.Value * multiplier)));
            output.Write(processor.Combo.Value);
        }
        for (int i = 0; i < notes.Length; i++)
        {
            // 录像可以在任意物件前或长按中途失败，不能要求所有尾判都存在。
            if (notes[i] is HoldNote ? observed[i] is not (0 or 1 or 3 or 5 or 7) : observed[i] > 1)
                throw new InvalidDataException("Incomplete mania actions");
        }
        return new {
            mania = 1, events = count, highest = processor.HighestCombo.Value,
            version = typeof(ManiaRuleset).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()
                ?.InformationalVersion.Split('+')[0],
        };
    }
}
