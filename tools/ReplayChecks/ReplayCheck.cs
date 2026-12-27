using System.Text.Json;
using NUnit.Framework;
using osu.Framework.Screens;
using osu.Framework.Testing;
using osu.Game.Beatmaps;
using osu.Game.Rulesets;
using osu.Game.Rulesets.Catch;
using osu.Game.Rulesets.Mania;
using osu.Game.Rulesets.Mods;
using osu.Game.Rulesets.Osu;
using osu.Game.Rulesets.Scoring;
using osu.Game.Rulesets.Taiko;
using osu.Game.Scoring;
using osu.Game.Scoring.Legacy;
using osu.Game.Screens.Play;
using osu.Game.Tests.Visual;

// 与 LazerPerformance 分工不同。这里直接重放 .osr 的原始输入，用于检验判定本身。
// https://github.com/ppy/osu/blob/master/osu.Game/Tests/Visual/LegacyReplayPlaybackTestScene.cs
[HeadlessTest]
public partial class ReplayCheck : ScreenTestScene
{
    protected override bool UseFreshStoragePerRun => true;

    protected override Ruleset CreateRuleset() => Program.Mode switch
    {
        0 => new OsuRuleset(),
        1 => new TaikoRuleset(),
        2 => new CatchRuleset(),
        3 => new ManiaRuleset(),
        _ => throw new InvalidDataException()
    };

    private sealed class LocalDecoder(WorkingBeatmap beatmap, Ruleset ruleset) : LegacyScoreDecoder
    {
        protected override Ruleset GetRuleset(int id) => id == Program.Mode ? ruleset : throw new InvalidDataException();
        protected override WorkingBeatmap GetBeatmap(string hash) => beatmap;
    }

    private sealed partial class ObservedPlayer(Score score) : ReplayPlayer(score)
    {
        // TimeAbsolute 受判定窗口限制，记录规则集实际应用这次判定的时钟。
        public double At => DrawableRuleset.FrameStableClock.CurrentTime;

        // ReplayPlayer 在失败时显示自己的回放界面，未必设置 GameplayState.HasFailed。
        // 到最后一帧就能核对全部原始输入，不必等待后面未游玩的部分。
        private readonly double lastFrame = score.Replay.Frames.Last().Time;
        private bool failed;
        public bool Finished => GameplayState.HasCompleted || failed || At >= lastFrame;

        protected override void PerformFail()
        {
            base.PerformFail();
            failed = true;
        }
    }

    private readonly record struct Point(string Object, double Start, double Time, string Kind, long Score, long Current, int Combo, double? Rate);

    [Test]
    public void ReplayInputs()
    {
        var points = new List<Point>();
        ObservedPlayer player = null!;
        AddStep("load isolated input", () =>
        {
            string root = TestRunHeadlessGameHost.TemporaryTestDirectory + Path.DirectorySeparatorChar;
            if (!Path.GetFullPath(LocalStorage.GetFullPath(string.Empty)).StartsWith(root, StringComparison.OrdinalIgnoreCase))
                throw new InvalidOperationException("Unexpected storage");
            if (new FileInfo("local.osu").Length is < 1 or > 8388608 ||
                new FileInfo("local.osr").Length is < 1 or > 16777216)
                throw new InvalidDataException();

            // 无界面运行时默认没有加载外部规则集。确保原谱不会被误当成标准模式转谱。
            osu.Game.Beatmaps.Formats.Decoder.RegisterDependencies(new AssemblyRulesetStore(Program.Client));
            var flat = new FlatWorkingBeatmap("local.osu");
            var rules = CreateRuleset();
            if (flat.BeatmapInfo.Ruleset.OnlineID != Program.Mode)
                throw new InvalidDataException("Native difficulty required");

            Ruleset.Value = rules.RulesetInfo;
            Beatmap.Value = CreateWorkingBeatmap(flat.Beatmap);
            using var stream = File.OpenRead("local.osr");
            // LegacyScoreDecoder.Parse 会把旧分数迁移到最新版本。必须在解析前
            // 单独保留文件头的版本号，不能拿迁移后的版本计算原局的 Mods 倍率。
            using var header = new BinaryReader(stream, System.Text.Encoding.UTF8, leaveOpen: true);
            if (header.ReadByte() != Program.Mode) throw new InvalidDataException();
            int originalVersion = header.ReadInt32();
            if (originalVersion < 30000000) throw new InvalidDataException("Lazer replay required");
            stream.Position = 0;
            var source = new LocalDecoder(Beatmap.Value, rules).Parse(stream);
            var score = new Score
            {
                Replay = source.Replay,
                // 不传入原局分数、统计、最高连击、血量曲线或玩家身份。
                ScoreInfo = new ScoreInfo
                {
                    Ruleset = rules.RulesetInfo,
                    BeatmapInfo = Beatmap.Value.BeatmapInfo,
                    Mods = source.ScoreInfo.Mods,
                    TotalScoreVersion = originalVersion
                }
            };
            // ReplayPlayer 使用当前客户端的实时倍率，旧成绩可能采用另一个计分版本。
            // 两个读数都来自同一次独立重播，保留原始实时读数供交叉核对。
            var context = new ScoreMultiplierContext(flat.BeatmapInfo.Difficulty, score.ScoreInfo);
            double multiplier = rules.CreateScoreMultiplierCalculator(context).CalculateFor(score.ScoreInfo.Mods);
            if (!double.IsFinite(multiplier) || multiplier <= 0)
                throw new InvalidDataException("Invalid replay multiplier");
            SelectedMods.Value = score.ScoreInfo.Mods;
            player = new ObservedPlayer(score);
            player.OnLoadComplete += _ =>
            {
                var results = player.GameplayState.ScoreProcessor;
                var ramp = player.GameplayState.Mods.OfType<ModTimeRamp>().SingleOrDefault();
                var adaptive = player.GameplayState.Mods.OfType<ModAdaptiveSpeed>().SingleOrDefault();
                results.NewJudgement += result =>
                {
                    if (points.Count >= 100000) throw new InvalidDataException();
                    long versionedScore = checked((long)Math.Round(results.TotalScoreWithoutMods.Value * multiplier));
                    // AS 的 ApplyToRate 只返回初始设置。读取当前场地实际使用的倍率。
                    double? rate = adaptive?.SpeedChange.Value ?? ramp?.SpeedChange.Value;
                    points.Add(new Point(result.HitObject.GetType().Name, result.HitObject.StartTime,
                        player.At, result.Type.ToString(), versionedScore, results.TotalScore.Value, results.Combo.Value, rate));
                };
            };
            LoadScreen(player);
        });
        AddUntilStep("loaded", () => player.IsCurrentScreen());
        AddUntilStep("finished", () => player.Finished);
        AddStep("record results", () =>
        {
            if (points.Count == 0) throw new InvalidDataException();
            using var output = new StreamWriter(File.Open("events.jsonl", FileMode.CreateNew));
            foreach (var point in points)
                output.WriteLine(JsonSerializer.Serialize(point));
        });
    }
}
