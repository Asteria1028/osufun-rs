using System.Reflection;
using System.Text.Json;
using osu.Game.Beatmaps;
using osu.Game.Rulesets;
using osu.Game.Rulesets.Catch;
using osu.Game.Rulesets.Catch.Objects;
using osu.Game.Rulesets.Judgements;
using osu.Game.Rulesets.Mods;
using osu.Game.Rulesets.Objects;
using osu.Game.Rulesets.Scoring;
using osu.Game.Rulesets.Taiko;
using osu.Game.Rulesets.Taiko.Objects;
using osu.Game.Scoring;

// Rust 只传判定顺序、谱面目标时刻和结果。重新从原谱定位真实物件，
// 让客户端规则集处理满分分母、连击权重、奖励倍率和 Mods。
internal static class OtherReplayScore
{
    private const int maxEvents = 250_000;

    // 与 src/preview/recording/lanes/scoring.rs 的 Kind 保持一致。
    private enum Kind : byte
    {
        TaikoGreat, TaikoOk, TaikoMiss, DrumTick, StrongTick, StrongHit, Swell,
        Fruit, FruitMiss, Droplet, DropletMiss, Tiny, TinyMiss, Banana,
    }

    private readonly record struct Key(Kind Group, float Time, int Order) : IComparable<Key>
    {
        public int CompareTo(Key other)
        {
            int result = ((byte)Group).CompareTo((byte)other.Group);
            if (result == 0) result = Time.CompareTo(other.Time);
            return result != 0 ? result : Order.CompareTo(other.Order);
        }
    }

    private readonly record struct Target(Key Key, HitObject Object);
    private readonly record struct Step(Key Key, HitResult Result);
    private readonly record struct Bound(HitObject Object, HitResult Result);

    public static object Run(string directory, JsonElement request)
    {
        int mode = request.GetProperty("mode").GetInt32();
        int count = request.GetProperty("events").GetInt32();
        int objects = request.GetProperty("objects").GetInt32();
        int version = request.GetProperty("version").GetInt32();
        if (request.GetProperty("other").GetInt32() != 1 || mode is not (1 or 2) ||
            version < 30000016 || count is < 1 or > maxEvents || objects is < 1 or > 16000)
            throw new InvalidDataException("Invalid taiko or catch request");

        float until = float.PositiveInfinity;
        if (request.TryGetProperty("partial", out var partial) && partial.GetBoolean())
        {
            if (mode != 2 || !request.TryGetProperty("until", out var cutoff) ||
                cutoff.ValueKind != JsonValueKind.Number || !cutoff.TryGetSingle(out until) ||
                !float.IsFinite(until) || until < 0)
                throw new InvalidDataException("Invalid catch cutoff");
        }

        using var input = new BinaryReader(File.OpenRead(Path.Combine(directory, "events.bin")));
        if (input.BaseStream.Length != count * 5L)
            throw new InvalidDataException("Invalid event stream length");

        // 与谱面读取和 .osr 扩展数据共用上限，在反序列化和展开子节点之前检查。
        string path = Path.Combine(directory, "beatmap.osu");
        string modsPath = Path.Combine(directory, "mods.json");
        if (new FileInfo(path).Length is < 1 or > 16 * 1024 * 1024 ||
            new FileInfo(modsPath).Length is < 2 or > 256 * 1024)
            throw new InvalidDataException("Invalid input size");
        Ruleset rules = mode == 1 ? new TaikoRuleset() : new CatchRuleset();
        using var settings = JsonDocument.Parse(File.ReadAllBytes(modsPath));
        if (settings.RootElement.ValueKind != JsonValueKind.Array || settings.RootElement.GetArrayLength() > 64)
            throw new InvalidDataException("Invalid mod list");
        var mods = Program.DecodeMods(rules, settings.RootElement);
        if (mods.Any(m => m is UnknownMod))
            throw new InvalidDataException("Unsupported taiko or catch mod");

        var working = new FlatWorkingBeatmap(path);
        if (working.BeatmapInfo.Ruleset.OnlineID != mode || working.Beatmap.HitObjects.Count != objects)
            throw new InvalidDataException("Native taiko or catch map required");
        var beatmap = working.GetPlayableBeatmap(rules.RulesetInfo, mods);
        if (beatmap.HitObjects.Count != objects)
            throw new InvalidDataException("Incompatible taiko or catch object count");
        var events = Match(beatmap.HitObjects, mode, input, count, until);

        // 提前失败只截断判定事件，仍须按整张可玩谱面初始化满分。
        using var processor = rules.CreateScoreProcessor();
        processor.Mods.Value = mods;
        processor.ApplyBeatmap(beatmap);
        foreach (var mod in mods.OfType<IApplicableToScoreProcessor>())
            mod.ApplyToScoreProcessor(processor);
        var context = new ScoreMultiplierContext(working.BeatmapInfo.Difficulty,
            new ScoreInfo(working.BeatmapInfo, rules.RulesetInfo) { TotalScoreVersion = version, Mods = mods });
        double multiplier = rules.CreateScoreMultiplierCalculator(context).CalculateFor(mods);
        if (!double.IsFinite(multiplier) || multiplier <= 0)
            throw new InvalidDataException("Invalid score multiplier");

        using var output = new BinaryWriter(File.Create(Path.Combine(directory, "scores.bin")));
        foreach (var e in events)
        {
            processor.ApplyResult(new JudgementResult(e.Object, e.Object.Judgement) { Type = e.Result });
            output.Write(checked((uint)Math.Round(processor.TotalScoreWithoutMods.Value * multiplier)));
            output.Write(checked((uint)processor.Combo.Value));
        }
        var assembly = rules.GetType().Assembly;
        return new {
            other = 1, events = count, highest = processor.HighestCombo.Value,
            version = assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion.Split('+')[0]
                ?? assembly.GetName().Version?.ToString() ?? throw new InvalidDataException("Unknown ruleset version"),
        };
    }

    private static Step Read(BinaryReader input, int mode, int order, float until)
    {
        float time = input.ReadSingle();
        var kind = (Kind)input.ReadByte();
        if (!float.IsFinite(time) || time > until || (mode == 1) != (kind < Kind.Fruit))
            throw new InvalidDataException("Invalid event mode or target time");
        var (group, result) = kind switch
        {
            Kind.TaikoGreat => (Kind.TaikoGreat, HitResult.Great),
            Kind.TaikoOk => (Kind.TaikoGreat, HitResult.Ok),
            Kind.TaikoMiss => (Kind.TaikoGreat, HitResult.Miss),
            Kind.DrumTick => (kind, HitResult.SmallBonus),
            Kind.StrongTick or Kind.StrongHit or Kind.Swell or Kind.Banana => (kind, HitResult.LargeBonus),
            Kind.Fruit => (kind, HitResult.Great),
            Kind.FruitMiss => (Kind.Fruit, HitResult.Miss),
            Kind.Droplet => (kind, HitResult.LargeTickHit),
            Kind.DropletMiss => (Kind.Droplet, HitResult.LargeTickMiss),
            Kind.Tiny => (kind, HitResult.SmallTickHit),
            Kind.TinyMiss => (Kind.Tiny, HitResult.SmallTickMiss),
            _ => throw new InvalidDataException("Invalid event kind")
        };
        return new Step(new Key(group, time, order), result);
    }

    private static Bound[] Match(IEnumerable<HitObject> objects, int mode, BinaryReader input, int count, float until)
    {
        var targets = new List<Target>(count);
        int nodes = 0, scoring = 0;
        void Visit(HitObject obj)
        {
            if (++nodes > maxEvents * 2)
                throw new InvalidDataException("Too many nested objects");
            Kind? kind = obj switch
            {
                Hit when mode == 1 => Kind.TaikoGreat,
                Hit.StrongNestedHit when mode == 1 => Kind.StrongHit,
                DrumRollTick when mode == 1 => Kind.DrumTick,
                DrumRollTick.StrongNestedHit when mode == 1 => Kind.StrongTick,
                Swell when mode == 1 => Kind.Swell,
                // 连打本体的大音符子物件及转盘敲击不加分，只有刻度强击和完成转盘才有奖励。
                DrumRoll or DrumRoll.StrongNestedHit or SwellTick when mode == 1 => null,
                Banana when mode == 2 => Kind.Banana,
                TinyDroplet when mode == 2 => Kind.Tiny,
                Droplet when mode == 2 => Kind.Droplet,
                Fruit when mode == 2 => Kind.Fruit,
                JuiceStream or BananaShower when mode == 2 => null,
                _ => throw new InvalidDataException("Unsupported taiko or catch object")
            };
            if (kind is Kind group)
            {
                if (++scoring > maxEvents)
                    throw new InvalidDataException("Too many scoring targets");
                float time = (float)obj.StartTime;
                if (!float.IsFinite(time))
                    throw new InvalidDataException("Invalid ruleset target time");
                // Rust 以 f32 记录目标时刻和截止时间。先在相同精度下保留闭区间，
                // 后续配对的半毫秒容差不能借用失败后的节点。仍逐个检查容器内的子物件。
                if (time <= until)
                    targets.Add(new Target(new Key(group, time, targets.Count), obj));
            }
            else if (obj.Judgement.MaxResult != HitResult.IgnoreHit)
                throw new InvalidDataException("Unexpected scoring object");
            foreach (var child in obj.NestedHitObjects)
                Visit(child);
        }
        foreach (var obj in objects) Visit(obj);
        if (count > targets.Count)
            throw new InvalidDataException("Excess events");

        // 匹配时按类型、目标时刻和原顺序归并，计分时还原输入顺序。
        // 同时刻的多个水果或同刻度的两次奖励都只消费对应物件一次。
        var steps = new Step[count];
        for (int i = 0; i < count; i++)
            steps[i] = Read(input, mode, i, until);
        Array.Sort(steps, static (a, b) => a.Key.CompareTo(b.Key));
        targets.Sort(static (a, b) => a.Key.CompareTo(b.Key));

        var result = new Bound[count];
        int index = 0;
        foreach (var target in targets)
        {
            Kind group = target.Key.Group;
            if (index == count || steps[index].Key.Group != group ||
                Math.Abs(steps[index].Key.Time - target.Key.Time) > 0.5f)
            {
                // 香蕉、连打点、强击和转盘奖励未命中时不发事件。截止时刻及以前的其余接取判定必须完整。
                if (group is Kind.Fruit or Kind.Droplet or Kind.Tiny ||
                    group == Kind.TaikoGreat && index < count && steps[index].Key.Group == group)
                    throw new InvalidDataException("Missing required judgement");
                continue;
            }
            var step = steps[index++];
            var judgement = target.Object.Judgement;
            if (step.Result != judgement.MaxResult && step.Result != judgement.MinResult &&
                !(target.Object is Hit && step.Result == HitResult.Ok))
                throw new InvalidDataException("Incompatible ruleset judgement");
            result[step.Key.Order] = new Bound(target.Object, step.Result);
        }
        if (index != count)
            throw new InvalidDataException("Unmatched replay event");
        if (mode == 1) ValidateStrongHits(result);
        return result;
    }

    private static void ValidateStrongHits(Bound[] events)
    {
        // 两种奖励的倍率不同，必须确认真实父物件已在此前命中。
        // 连打的强击与刻度一起获得，普通大音符则允许只打第一手。
        var pending = new HashSet<HitObject>(ReferenceEqualityComparer.Instance);
        int rolls = 0;
        foreach (var e in events)
        {
            switch (e.Object)
            {
                case Hit { IsStrong: true } when e.Result != HitResult.Miss:
                    pending.Add(e.Object);
                    break;
                case DrumRollTick { IsStrong: true }:
                    pending.Add(e.Object);
                    rolls++;
                    break;
                case StrongNestedHitObject bonus:
                    if (!pending.Remove(bonus.Parent))
                        throw new InvalidDataException("Strong bonus without a hit");
                    if (bonus.Parent is DrumRollTick) rolls--;
                    break;
            }
        }
        if (rolls != 0)
            throw new InvalidDataException("Missing strong drum roll bonus");
    }
}
