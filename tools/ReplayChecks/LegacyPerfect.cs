using System.Runtime.CompilerServices;
using System.Text.Json;
using osu.Game.Beatmaps;
using osu.Game.Rulesets;
using osu.Game.Rulesets.Catch;
using osu.Game.Rulesets.Mods;
using osu.Game.Rulesets.Scoring.Legacy;
using osu.Game.Rulesets.Taiko;

internal static class LegacyPerfect
{
    // 仅核对无 Mods 满分。只接收合成谱面，不读录像头、玩家输入或结算。
    [MethodImpl(MethodImplOptions.NoInlining)]
    internal static int Run()
    {
        if (File.Exists("client.realm") || File.Exists("local.osr") ||
            new FileInfo("local.osu").Length is < 1 or > 1048576)
            return 2;

        osu.Game.Beatmaps.Formats.Decoder.RegisterDependencies(new AssemblyRulesetStore(Program.Client));
        var map = new FlatWorkingBeatmap("local.osu");
        Ruleset rules = Program.Mode switch
        {
            1 => new TaikoRuleset(),
            2 => new CatchRuleset(),
            _ => throw new InvalidDataException()
        };
        ILegacyScoreSimulator simulator = rules switch
        {
            TaikoRuleset taiko => taiko.CreateLegacyScoreSimulator(),
            CatchRuleset fruits => fruits.CreateLegacyScoreSimulator(),
            _ => throw new InvalidDataException()
        };
        var playable = map.GetPlayableBeatmap(rules.RulesetInfo, Array.Empty<Mod>());
        var ideal = simulator.Simulate(map, playable);
        using var result = File.Open("ideal.json", FileMode.CreateNew);
        JsonSerializer.Serialize(result, new
        {
            score = checked(ideal.ComboScore + ideal.AccuracyScore + ideal.BonusScore),
            combo = ideal.MaxCombo
        });
        return 0;
    }
}
