using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Runtime.Loader;
using NUnit.Framework.Api;
using NUnit.Framework.Interfaces;
using NUnit.Framework.Internal;
using osu.Framework.Testing;

// 客户端测试组件在进程外运行。入口本身不得引用客户端类型，先注册解析器。
internal static class Program
{
    internal static int Mode { get; private set; }
    internal static string Client { get; private set; } = null!;

    public static int Main(string[] args)
    {
        if (args.Length is < 2 or > 3 || !int.TryParse(args[1], out int mode) || mode is < 0 or > 3 ||
            (args.Length == 3 && args[2] != "--legacy-perfect"))
            return 2;

        Mode = mode;
        Client = Path.GetFullPath(args[0]);
        AssemblyLoadContext.Default.Resolving += (ctx, id) =>
        {
            if (id.Name == null || Path.GetFileName(id.Name) != id.Name) return null;
            string path = Path.Combine(Client, id.Name + ".dll");
            return File.Exists(path) ? ctx.LoadFromAssemblyPath(path) : null;
        };
        AssemblyLoadContext.Default.ResolvingUnmanagedDll += (_, name) =>
        {
            if (Path.GetFileName(name) != name) return IntPtr.Zero;
            string path = Path.Combine(Client, name.EndsWith(".dll", StringComparison.OrdinalIgnoreCase) ? name : name + ".dll");
            return File.Exists(path) && NativeLibrary.TryLoad(path, out var ptr) ? ptr : IntPtr.Zero;
        };

        try
        {
            if (OperatingSystem.IsWindows())
            {
                using var worker = System.Diagnostics.Process.GetCurrentProcess();
                worker.PriorityClass = System.Diagnostics.ProcessPriorityClass.BelowNormal;
            }
            return args.Length == 3 ? LegacyPerfect.Run() : Inspect();
        }
        catch (Exception)
        {
            // 外部异常可能包含本机路径和玩家名。
            return 3;
        }
    }

    [MethodImpl(MethodImplOptions.NoInlining)]
    private static int Inspect()
    {
        // 调用方每局提供独立的临时工作目录，不能复用游戏目录或真实数据库。
        string storage = Path.GetFullPath("sandbox");
        if (Directory.Exists(storage) || File.Exists("client.realm") || File.Exists("events.jsonl"))
            return 2;
        TestRunHeadlessGameHost.TemporaryTestDirectory = storage;
        Directory.CreateDirectory(storage);
        var runner = new NUnitTestAssemblyRunner(new DefaultTestAssemblyBuilder());
        runner.Load(Assembly.GetExecutingAssembly(), new Dictionary<string, object> { ["NumberOfTestWorkers"] = 0 });
        var result = runner.Run(new Silent(), TestFilter.Empty);
        return result.FailCount == 0 && File.Exists("events.jsonl") ? 0 : 1;
    }

    private sealed class Silent : ITestListener
    {
        public void TestStarted(ITest test) { }
        public void TestFinished(ITestResult result) { }
        public void TestOutput(TestOutput output) { }
        public void SendMessage(TestMessage message) { }
    }
}
