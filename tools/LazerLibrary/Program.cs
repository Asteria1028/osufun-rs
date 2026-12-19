// The worker only opens a disposable copy. Never construct RealmAccess here:
// its startup routine migrates data and purges pending deletions.
using System.Reflection;
using System.Runtime.InteropServices;
using System.Runtime.Loader;
using System.Text.Json;
using osu.Game.Beatmaps;
using osu.Game.Collections;
using osu.Game.Database;
using osu.Game.Scoring;
using Realms;

internal static class Program
{
    private const string database = "snapshot.realm";

    public static int Main(string[] args)
    {
        if (args.Length != 1 || !File.Exists(database)) return 2;
        var root = Path.GetFullPath(args[0]);
        AssemblyLoadContext.Default.Resolving += (context, name) =>
        {
            if (name.Name == null || Path.GetFileName(name.Name) != name.Name) return null;
            var path = Path.Combine(root, name.Name + ".dll");
            return File.Exists(path) ? context.LoadFromAssemblyPath(path) : null;
        };
        try
        {
            var runtime = AssemblyLoadContext.Default.LoadFromAssemblyPath(Path.Combine(root, "Realm.dll"));
            NativeLibrary.SetDllImportResolver(runtime, (lib, _, _) =>
                lib is "realm-wrappers" or "realm-wrappers.dll" or "librealm-wrappers.so"
                    ? NativeLibrary.Load(Path.Combine(root, OperatingSystem.IsLinux() ? "librealm-wrappers.so" : "realm-wrappers.dll"))
                    : IntPtr.Zero);
            Run();
            return 0;
        }
        catch (Exception e)
        {
            Console.Error.WriteLine(e.GetBaseException().Message);
            return 1;
        }
    }

    private sealed record Request(Guid[] ids, bool keep_scores, bool keep_collections, bool measure);
    private sealed record Entry(Guid id, int sid, string title, string artist, string mapper,
        int status, int count, int modes, double stars, double length, long? played, bool scored, bool collected,
        double lowest, double? bpm, long added, int keys, bool video, bool storyboard, string[]? files);

    private static RealmConfiguration Config(bool readOnly)
    {
        var version = typeof(RealmAccess).GetField("schema_version", BindingFlags.Static | BindingFlags.NonPublic)
            ?.GetRawConstantValue() ?? throw new InvalidDataException("Unknown lazer schema");
        return new RealmConfiguration(Path.GetFullPath(database))
        {
            IsReadOnly = readOnly,
            SchemaVersion = Convert.ToUInt64(version),
            MigrationCallback = readOnly ? null : (_, _) => throw new InvalidDataException("Schema migration refused"),
        };
    }

    private sealed class Protection
    {
        private readonly HashSet<string> scores = new(StringComparer.OrdinalIgnoreCase);
        private readonly HashSet<string> collections = new(StringComparer.OrdinalIgnoreCase);

        internal Protection(Realm realm)
        {
            foreach (var score in realm.All<ScoreInfo>())
            {
                scores.Add(score.BeatmapHash);
                if (score.BeatmapInfo is { } map) scores.Add(map.Hash);
            }
            foreach (var collection in realm.All<BeatmapCollection>())
                collections.UnionWith(collection.BeatmapMD5Hashes);
        }

        internal Entry? Describe(BeatmapSetInfo set, bool measure = false)
        {
            if (set.DeletePending || set.Protected || set.OnlineID <= 0 || set.ID == Guid.Empty ||
                set.Status == BeatmapOnlineStatus.LocallyModified || set.Beatmaps.Count == 0) return null;

            double stars = 0, length = 0, lowest = double.MaxValue;
            double? bpm = 0;
            int modes = 0, keys = -1;
            bool scored = false, collected = false;
            long? played = null;
            // Include hidden difficulties and every ruleset in the same set.
            foreach (var map in set.Beatmaps)
            {
                int mode = map.Ruleset?.OnlineID ?? -1;
                double sr = map.StarRating, ms = map.Length;
                if (mode is < 0 or > 3 || !double.IsFinite(sr) || sr <= 0 ||
                    !double.IsFinite(ms) || ms < 0 || map.OnlineID <= 0 ||
                    map.Status == BeatmapOnlineStatus.LocallyModified || map.LastLocalUpdate != null ||
                    map.Hash.Length != 64 || map.MD5Hash.Length != 32 || map.BeatmapSet?.ID != set.ID)
                    return null;
                stars = Math.Max(stars, sr);
                lowest = Math.Min(lowest, sr);
                if (bpm.HasValue)
                    bpm = double.IsFinite(map.BPM) && map.BPM > 0 ? Math.Max(map.BPM, bpm.Value) : null;
                // Keys are meaningful only when every native difficulty is mania with the same key count.
                int currentKeys = mode == 3 && map.Difficulty?.CircleSize is > 0 and <= 18
                    ? (int)Math.Round(map.Difficulty.CircleSize) : 0;
                if (keys < 0) keys = currentKeys;
                else if (keys != currentKeys) keys = 0;
                length = Math.Max(length, ms);
                modes |= 1 << mode;
                scored |= scores.Contains(map.Hash);
                collected |= collections.Contains(map.MD5Hash) || collections.Contains(map.OnlineMD5Hash);
                if (map.LastPlayed is { } date)
                    played = Math.Max(played ?? 0, date.ToUnixTimeSeconds());
            }
            var info = set.Beatmaps[0].Metadata;
            if (info == null) return null;
            bool video = false, storyboard = false;
            HashSet<string>? hashes = measure ? new(StringComparer.OrdinalIgnoreCase) : null;
            foreach (var usage in set.Files)
            {
                var ext = Path.GetExtension(usage.Filename)?.ToLowerInvariant();
                video |= ext is ".mp4" or ".avi" or ".mkv" or ".webm" or ".flv" or ".mov" or ".m4v" or ".wmv" or ".mpg" or ".mpeg";
                storyboard |= ext == ".osb";
                hashes?.Add(usage.File?.Hash ?? "");
            }
            return new Entry(set.ID, set.OnlineID, info.Title, info.Artist, info.Author?.Username ?? "",
                set.StatusInt, set.Beatmaps.Count, modes, stars, length, played, scored, collected,
                lowest, bpm, set.DateAdded.ToUnixTimeSeconds(), keys, video, storyboard, hashes?.ToArray());
        }
    }

    static void Run()
    {
        var request = JsonSerializer.Deserialize<Request>(Console.In.ReadToEnd()) ?? throw new InvalidDataException();
        // A measurement request never writes. With IDs, only recheck the
        // selected sets in the validated working copy before a separate apply.
        if (request.ids.Length == 0 || request.measure)
        {
            using var realm = Realm.GetInstance(Config(true));
            var protection = new Protection(realm);
            using var output = new StreamWriter(Console.OpenStandardOutput(), new System.Text.UTF8Encoding(false), 65536);
            IEnumerable<BeatmapSetInfo> sets = request.ids.Length == 0
                ? realm.All<BeatmapSetInfo>()
                : request.ids.Select(id => realm.Find<BeatmapSetInfo>(id) ?? throw new InvalidDataException("Missing beatmap set"));
            int total = 0;
            foreach (var set in sets)
            {
                if (set.DeletePending) continue;
                total++;
                if (protection.Describe(set, request.measure) is { } entry)
                    output.WriteLine(JsonSerializer.Serialize(entry));
            }
            // Count trailer distinguishes a complete scan from truncated output.
            output.WriteLine(total);
            return;
        }

        using (var realm = Realm.GetInstance(Config(false)))
        using (var transaction = realm.BeginWrite())
        {
            var protection = new Protection(realm);
            foreach (var id in request.ids)
            {
                var set = realm.Find<BeatmapSetInfo>(id) ?? throw new InvalidDataException("Missing beatmap set");
                if (protection.Describe(set) is not { } entry ||
                    (entry.scored && request.keep_scores) || (entry.collected && request.keep_collections))
                    throw new InvalidDataException("Protected or changed beatmap set");
                set.DeletePending = true;
            }
            transaction.Commit();
        }
        using var check = Realm.GetInstance(Config(true));
        if (request.ids.Any(id => check.Find<BeatmapSetInfo>(id)?.DeletePending != true))
            throw new InvalidDataException("Write verification failed");
        Console.Write(request.ids.Length);
    }
}
