using System.Reflection;
using System.Text.Json;
using osu.Game.Beatmaps;
using osu.Game.Rulesets.Judgements;
using osu.Game.Rulesets.Mods;
using osu.Game.Rulesets.Objects;
using osu.Game.Rulesets.Osu;
using osu.Game.Rulesets.Osu.Objects;
using osu.Game.Rulesets.Scoring;
using osu.Game.Scoring;

// Rust 还原按键、光标跟随与转圈时刻。这里使用本机的可玩谱面、命中窗口、
// Judgement 和 ScoreProcessor，不读取 .osr 结算分、连击或命中总数。
internal static class ReplayScore
{
    // 与 src/preview/recording/score/official.rs 共用。顺序独立于游戏枚举值。
    private enum Part : byte { Circle, Head, Tick, Repeat, Tail, Slider, Spinner, Spin }
    private enum Grade : byte { Miss, Meh, Ok, Great, Drop, Hit }

    public static object Run(string directory, JsonElement request)
    {
        int count = request.GetProperty("events").GetInt32();
        int version = request.GetProperty("version").GetInt32();
        if (request.GetProperty("timeline").GetInt32() != 1 || count is < 1 or > 1_000_000)
            throw new InvalidDataException("Invalid replay event count");

        var ruleset = new OsuRuleset();
        using var settings = JsonDocument.Parse(File.ReadAllBytes(Path.Combine(directory, "mods.json")));
        var mods = Program.DecodeMods(ruleset, settings.RootElement);
        if (mods.Any(m => m is UnknownMod))
            throw new InvalidDataException("Unsupported mod");
        bool strict = mods.Any(m => m.Acronym == "ST");

        var working = new FlatWorkingBeatmap(Path.Combine(directory, "beatmap.osu"));
        var beatmap = working.GetPlayableBeatmap(ruleset.RulesetInfo, mods);
        var objects = beatmap.HitObjects.ToArray();
        if (objects.Length != request.GetProperty("objects").GetInt32())
            throw new InvalidDataException("Incompatible object layout");

        // ApplyBeatmap 会先模拟整张图的满分，退出或失败时分母仍是完整谱面。
        using var processor = ruleset.CreateScoreProcessor();
        processor.Mods.Value = mods;
        processor.ApplyBeatmap(beatmap);
        foreach (var mod in mods.OfType<IApplicableToScoreProcessor>())
            mod.ApplyToScoreProcessor(processor);

        // 游戏内实时计分默认采用当前版本。重播旧成绩需显式传入计分版本，
        // 由规则集选择 V1 或 V2，再对已取整的未加成分数应用倍率。
        var context = new ScoreMultiplierContext(working.BeatmapInfo.Difficulty,
            new ScoreInfo(working.BeatmapInfo, ruleset.RulesetInfo) { TotalScoreVersion = version, Mods = mods });
        double multiplier = ruleset.CreateScoreMultiplierCalculator(context).CalculateFor(mods);
        if (!double.IsFinite(multiplier) || multiplier <= 0)
            throw new InvalidDataException("Invalid multiplier");

        using var events = new BinaryReader(File.OpenRead(Path.Combine(directory, "events.bin")));
        using var output = new BinaryWriter(File.Create(Path.Combine(directory, "scores.bin")));
        int[] nested = new int[objects.Length];
        for (int i = 0; i < count; i++)
        {
            int index = events.ReadInt32();
            Part part = (Part)events.ReadByte();
            Grade input = (Grade)events.ReadByte();
            float time = events.ReadSingle();
            HitObject parent = objects[index];
            HitObject obj = part switch
            {
                Part.Circle when parent is HitCircle => parent,
                Part.Spinner when parent is Spinner => parent,
                Part.Slider when parent is Slider { ClassicSliderBehaviour: true } => parent,
                Part.Spin when parent is Spinner => parent.NestedHitObjects[nested[index]++],
                // ST 断跟时尾判可早于折返与刻度。直接取尾部，不占用下一个刻度的序号。
                Part.Tail when strict && parent is Slider slider => slider.TailCircle,
                Part.Head or Part.Tick or Part.Repeat or Part.Tail when parent is Slider =>
                    parent.NestedHitObjects[nested[index]++],
                _ => throw new InvalidDataException("Incompatible replay object")
            };
            // 相同时间的不同物件也可能交错出现。每个滑条或转盘单独推进子节点。
            if (part == Part.Head && obj is not SliderHeadCircle ||
                part == Part.Tick && obj is not SliderTick ||
                part == Part.Repeat && obj is not SliderRepeat ||
                part == Part.Tail && obj is not SliderTailCircle ||
                part == Part.Spin && obj is not SpinnerTick)
                throw new InvalidDataException("Incompatible nested object");

            var judgement = obj.Judgement;
            var hit = input switch
            {
                Grade.Miss or Grade.Drop => judgement.MinResult,
                _ when part is Part.Circle or Part.Head && judgement.MaxResult == HitResult.Great =>
                    obj.HitWindows.ResultFor(time - obj.StartTime),
                Grade.Great or Grade.Hit => judgement.MaxResult,
                Grade.Ok => HitResult.Ok,
                Grade.Meh => HitResult.Meh,
                _ => throw new InvalidDataException("Unsupported replay judgement")
            };
            var result = new JudgementResult(obj, judgement) { Type = hit };
            processor.ApplyResult(result);
            var grade = hit switch
            {
                HitResult.Great => Grade.Great,
                HitResult.Ok => Grade.Ok,
                HitResult.Meh => Grade.Meh,
                HitResult.Miss => Grade.Miss,
                _ when hit == judgement.MaxResult => Grade.Hit,
                _ when hit == judgement.MinResult => Grade.Drop,
                _ => throw new InvalidDataException("Unknown hit result")
            };
            output.Write(checked((uint)Math.Round(processor.TotalScoreWithoutMods.Value * multiplier)));
            output.Write(processor.Combo.Value);
            output.Write((float)processor.Accuracy.Value);
            output.Write((byte)grade);
        }
        if (events.BaseStream.Position != events.BaseStream.Length)
            throw new InvalidDataException("Unexpected replay data");
        return new {
            timeline = 1, events = count, multiplier, highest = processor.HighestCombo.Value,
            version = typeof(OsuRuleset).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()
                ?.InformationalVersion.Split('+')[0],
        };
    }
}
