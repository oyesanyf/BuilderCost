using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net;
using System.Runtime.InteropServices;
using System.ServiceProcess;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using Microsoft.Win32;

namespace BuilderCostStudio.ServiceHost
{
    internal static class NativeJobObject
    {
        private const int JobObjectExtendedLimitInformation = 9;
        private const uint JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x2000;

        [StructLayout(LayoutKind.Sequential)]
        private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
        {
            public long PerProcessUserTimeLimit;
            public long PerJobUserTimeLimit;
            public uint LimitFlags;
            public UIntPtr MinimumWorkingSetSize;
            public UIntPtr MaximumWorkingSetSize;
            public uint ActiveProcessLimit;
            public UIntPtr Affinity;
            public uint PriorityClass;
            public uint SchedulingClass;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct IO_COUNTERS
        {
            public ulong ReadOperationCount;
            public ulong WriteOperationCount;
            public ulong OtherOperationCount;
            public ulong ReadTransferCount;
            public ulong WriteTransferCount;
            public ulong OtherTransferCount;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
        {
            public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
            public IO_COUNTERS IoInfo;
            public UIntPtr ProcessMemoryLimit;
            public UIntPtr JobMemoryLimit;
            public UIntPtr PeakProcessMemoryUsed;
            public UIntPtr PeakJobMemoryUsed;
        }

        [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
        private static extern IntPtr CreateJobObject(IntPtr lpJobAttributes, string lpName);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool SetInformationJobObject(
            IntPtr hJob,
            int infoType,
            IntPtr lpJobObjectInfo,
            uint cbJobObjectInfoLength);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);

        [DllImport("kernel32.dll", SetLastError = true)]
        private static extern bool CloseHandle(IntPtr hObject);

        public static IntPtr CreateKillOnCloseJob()
        {
            IntPtr job = CreateJobObject(IntPtr.Zero, null);
            if (job == IntPtr.Zero)
            {
                return IntPtr.Zero;
            }

            JOBOBJECT_EXTENDED_LIMIT_INFORMATION info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            int length = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
            IntPtr ptr = Marshal.AllocHGlobal(length);
            try
            {
                Marshal.StructureToPtr(info, ptr, false);
                if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, ptr, (uint)length))
                {
                    CloseHandle(job);
                    return IntPtr.Zero;
                }
            }
            finally
            {
                Marshal.FreeHGlobal(ptr);
            }

            return job;
        }

        public static void Assign(IntPtr job, Process proc)
        {
            if (job == IntPtr.Zero || proc == null)
            {
                return;
            }
            try
            {
                AssignProcessToJobObject(job, proc.Handle);
            }
            catch
            {
                // Best-effort if process is already nested in a restrictive job on older Windows
            }
        }

        public static void Close(ref IntPtr job)
        {
            if (job != IntPtr.Zero)
            {
                try
                {
                    CloseHandle(job);
                }
                catch
                {
                }
                job = IntPtr.Zero;
            }
        }
    }

    internal sealed class ServiceLogger
    {
        private const long MaxLogBytes = 10 * 1024 * 1024; // 10 MB per log segment
        private readonly object _sync = new object();
        private readonly string _logPath;
        private readonly bool _mirrorToConsole;

        public ServiceLogger(string logDir, bool mirrorToConsole)
        {
            _mirrorToConsole = mirrorToConsole;
            Directory.CreateDirectory(logDir);
            _logPath = Path.Combine(logDir, "service.log");
        }

        public string LogPath
        {
            get { return _logPath; }
        }

        public void Log(string level, string message)
        {
            string line = string.Format(
                "[{0:yyyy-MM-dd HH:mm:ss.fff}Z] [{1}] {2}",
                DateTime.UtcNow,
                level,
                message ?? string.Empty);

            lock (_sync)
            {
                try
                {
                    RotateIfNeeded();
                    File.AppendAllText(_logPath, line + Environment.NewLine, Encoding.UTF8);
                }
                catch
                {
                    // Avoid crashing the service on transient log-file contention
                }

                if (_mirrorToConsole)
                {
                    try
                    {
                        Console.WriteLine(line);
                    }
                    catch
                    {
                    }
                }
            }
        }

        public void Info(string message) { Log("INFO", message); }
        public void Warn(string message) { Log("WARN", message); }
        public void Error(string message) { Log("ERROR", message); }

        private void RotateIfNeeded()
        {
            if (!File.Exists(_logPath))
            {
                return;
            }
            FileInfo fi = new FileInfo(_logPath);
            if (fi.Length < MaxLogBytes)
            {
                return;
            }
            string prev2 = _logPath + ".2";
            string prev1 = _logPath + ".1";
            if (File.Exists(prev2))
            {
                File.Delete(prev2);
            }
            if (File.Exists(prev1))
            {
                File.Move(prev1, prev2);
            }
            File.Move(_logPath, prev1);
        }
    }

    internal static class RuntimeDiscovery
    {
        public const string WindowsServiceName = "BuilderCostStudio";

        private static readonly Regex FrontendUrlRegex = new Regex(
            "\"frontend_url\"\\s*:\\s*\"([^\"]+)\"",
            RegexOptions.Compiled | RegexOptions.IgnoreCase);

        private static readonly Regex ProductCodeGuidRegex = new Regex(
            "^\\{[0-9A-Fa-f]{8}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{4}-[0-9A-Fa-f]{12}\\}$",
            RegexOptions.Compiled);

        public static int UninstallLegacyPerUserInstallations()
        {
            HashSet<string> productCodes = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            RegistryView[] views = new[] { RegistryView.Registry64, RegistryView.Registry32 };
            foreach (RegistryView view in views)
            {
                try
                {
                    using (RegistryKey root = RegistryKey.OpenBaseKey(RegistryHive.CurrentUser, view))
                    using (RegistryKey uninstall = root.OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"))
                    {
                        if (uninstall == null)
                        {
                            continue;
                        }
                        foreach (string subName in uninstall.GetSubKeyNames())
                        {
                            if (!ProductCodeGuidRegex.IsMatch(subName))
                            {
                                continue;
                            }
                            using (RegistryKey entry = uninstall.OpenSubKey(subName))
                            {
                                if (entry == null)
                                {
                                    continue;
                                }
                                string displayName = entry.GetValue("DisplayName") as string;
                                object winInstObj = entry.GetValue("WindowsInstaller");
                                int winInst = 0;
                                if (winInstObj != null)
                                {
                                    int.TryParse(winInstObj.ToString(), out winInst);
                                }
                                if (winInst == 1 &&
                                    string.Equals(displayName, "BuilderCost Studio", StringComparison.OrdinalIgnoreCase))
                                {
                                    productCodes.Add(subName);
                                }
                            }
                        }
                    }
                }
                catch
                {
                }
            }

            foreach (string code in productCodes)
            {
                try
                {
                    Console.WriteLine("Uninstalling legacy per-user BuilderCost Studio MSI: " + code);
                    ProcessStartInfo psi = new ProcessStartInfo("msiexec.exe", string.Format("/x {0} /qn /norestart", code));
                    psi.UseShellExecute = false;
                    psi.CreateNoWindow = true;
                    using (Process p = Process.Start(psi))
                    {
                        if (p != null)
                        {
                            p.WaitForExit(120000);
                        }
                    }
                }
                catch
                {
                }
            }

            return 0;
        }

        public static string ResolveInstallDir()
        {
            string envDir = Environment.GetEnvironmentVariable("BUILDERCOST_INSTALL_DIR");
            if (!string.IsNullOrWhiteSpace(envDir) && Directory.Exists(envDir))
            {
                return envDir.TrimEnd('\\', '/');
            }
            string baseDir = AppDomain.CurrentDomain.BaseDirectory;
            if (!string.IsNullOrWhiteSpace(baseDir))
            {
                return baseDir.TrimEnd('\\', '/');
            }
            return Environment.CurrentDirectory.TrimEnd('\\', '/');
        }

        public static string ResolveProgramDataDir()
        {
            string overrideDir = Environment.GetEnvironmentVariable("BUILDERCOST_PROGRAM_DATA");
            if (!string.IsNullOrWhiteSpace(overrideDir))
            {
                return overrideDir.TrimEnd('\\', '/');
            }
            string commonAppData = Environment.GetFolderPath(Environment.SpecialFolder.CommonApplicationData);
            if (string.IsNullOrWhiteSpace(commonAppData))
            {
                commonAppData = @"C:\ProgramData";
            }
            return Path.Combine(commonAppData, "BuilderCostStudio");
        }

        public static string ResolveRuntimeFile()
        {
            string overrideFile = Environment.GetEnvironmentVariable("BUILDERCOST_RUNTIME_FILE");
            if (!string.IsNullOrWhiteSpace(overrideFile))
            {
                return overrideFile;
            }
            return Path.Combine(ResolveProgramDataDir(), "runtime.json");
        }

        public static string FindPython310Plus()
        {
            List<string> candidates = new List<string>();
            HashSet<string> seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

            AddCandidate(candidates, seen, Environment.GetEnvironmentVariable("BUILDERCOST_PYTHON_EXE"));
            AddCandidate(candidates, seen, ReadRegistryString(RegistryHive.LocalMachine, @"SOFTWARE\BuilderCostStudio", "PythonExe"));

            foreach (string p in FindInPath("python.exe"))
            {
                AddCandidate(candidates, seen, p);
            }

            foreach (string p in FindPythonFromRegistry(RegistryHive.LocalMachine))
            {
                AddCandidate(candidates, seen, p);
            }
            foreach (string p in FindPythonFromRegistry(RegistryHive.CurrentUser))
            {
                AddCandidate(candidates, seen, p);
            }

            string sysDrive = Environment.GetEnvironmentVariable("SystemDrive") ?? "C:";
            AddGlobCandidates(candidates, seen, sysDrive + @"\", "Python3*", "python.exe");
            AddGlobCandidates(candidates, seen, Path.Combine(sysDrive + @"\", "Program Files"), "Python3*", "python.exe");
            AddGlobCandidates(candidates, seen, Path.Combine(sysDrive + @"\", "Program Files (x86)"), "Python3*", "python.exe");

            // Under LocalSystem, inspect per-user Python installs under C:\Users\* as fallback
            string usersRoot = Path.Combine(sysDrive + @"\", "Users");
            if (Directory.Exists(usersRoot))
            {
                try
                {
                    foreach (string userDir in Directory.GetDirectories(usersRoot))
                    {
                        string localPyRoot = Path.Combine(userDir, @"AppData\Local\Programs\Python");
                        AddGlobCandidates(candidates, seen, localPyRoot, "Python3*", "python.exe");
                    }
                }
                catch
                {
                }
            }

            foreach (string cand in candidates)
            {
                if (IsPython310Plus(cand))
                {
                    return cand;
                }
            }

            return null;
        }

        public static string FindNodeExe()
        {
            List<string> candidates = new List<string>();
            HashSet<string> seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);

            AddCandidate(candidates, seen, Environment.GetEnvironmentVariable("BUILDERCOST_NODE_EXE"));
            AddCandidate(candidates, seen, ReadRegistryString(RegistryHive.LocalMachine, @"SOFTWARE\BuilderCostStudio", "NodeExe"));

            foreach (string p in FindInPath("node.exe"))
            {
                AddCandidate(candidates, seen, p);
            }

            string sysDrive = Environment.GetEnvironmentVariable("SystemDrive") ?? "C:";
            AddCandidate(candidates, seen, Path.Combine(sysDrive + @"\", @"Program Files\nodejs\node.exe"));
            AddCandidate(candidates, seen, Path.Combine(sysDrive + @"\", @"Program Files (x86)\nodejs\node.exe"));

            string usersRoot = Path.Combine(sysDrive + @"\", "Users");
            if (Directory.Exists(usersRoot))
            {
                try
                {
                    foreach (string userDir in Directory.GetDirectories(usersRoot))
                    {
                        AddCandidate(candidates, seen, Path.Combine(userDir, @"AppData\Local\Programs\nodejs\node.exe"));
                        string nvmDir = Path.Combine(userDir, @"AppData\Roaming\nvm");
                        AddGlobCandidates(candidates, seen, nvmDir, "v*", "node.exe");
                    }
                }
                catch
                {
                }
            }

            foreach (string cand in candidates)
            {
                if (File.Exists(cand))
                {
                    return cand;
                }
            }

            return null;
        }

        public static string GetWindowsServiceStatus()
        {
            try
            {
                using (ServiceController sc = new ServiceController(WindowsServiceName))
                {
                    return sc.Status.ToString();
                }
            }
            catch
            {
                return "NotInstalled";
            }
        }

        public static string ReadRuntimeFrontendUrl(string runtimeFile)
        {
            if (string.IsNullOrWhiteSpace(runtimeFile) || !File.Exists(runtimeFile))
            {
                return null;
            }
            try
            {
                string content = File.ReadAllText(runtimeFile, Encoding.UTF8);
                Match m = FrontendUrlRegex.Match(content);
                if (m.Success)
                {
                    string candidate = m.Groups[1].Value.Trim();
                    if (IsSafeLoopbackHttpUrl(candidate))
                    {
                        return candidate;
                    }
                }
            }
            catch
            {
            }
            return null;
        }

        public static bool IsSafeLoopbackHttpUrl(string url)
        {
            if (string.IsNullOrWhiteSpace(url))
            {
                return false;
            }
            Uri parsed;
            if (!Uri.TryCreate(url, UriKind.Absolute, out parsed))
            {
                return false;
            }
            if (!string.Equals(parsed.Scheme, "http", StringComparison.OrdinalIgnoreCase))
            {
                return false;
            }
            if (!string.Equals(parsed.Host, "127.0.0.1", StringComparison.OrdinalIgnoreCase) &&
                !string.Equals(parsed.Host, "localhost", StringComparison.OrdinalIgnoreCase))
            {
                return false;
            }
            return parsed.Port > 0 && parsed.Port <= 65535;
        }

        public static bool IsHealthEndpointOk(string baseUrl, int timeoutMs)
        {
            if (!IsSafeLoopbackHttpUrl(baseUrl))
            {
                return false;
            }
            try
            {
                string healthUrl = baseUrl.TrimEnd('/') + "/healthz";
                HttpWebRequest req = (HttpWebRequest)WebRequest.Create(healthUrl);
                req.Method = "GET";
                req.Timeout = timeoutMs;
                req.ReadWriteTimeout = timeoutMs;
                req.AllowAutoRedirect = false;
                using (HttpWebResponse resp = (HttpWebResponse)req.GetResponse())
                {
                    if (resp.StatusCode != HttpStatusCode.OK)
                    {
                        return false;
                    }
                    using (Stream stream = resp.GetResponseStream())
                    {
                        if (stream == null)
                        {
                            return false;
                        }
                        using (StreamReader reader = new StreamReader(stream, Encoding.UTF8))
                        {
                            string body = reader.ReadToEnd();
                            return body != null && body.IndexOf("backend_url", StringComparison.OrdinalIgnoreCase) >= 0;
                        }
                    }
                }
            }
            catch
            {
                return false;
            }
        }

        public static int OpenBrowserWhenReady(int waitSeconds, bool noWaitIfStopped, string explicitUrl)
        {
            string runtimeFile = ResolveRuntimeFile();
            DateTime deadline = DateTime.UtcNow.AddSeconds(Math.Max(1, waitSeconds));

            while (true)
            {
                List<string> urlsToTry = new List<string>();
                if (!string.IsNullOrWhiteSpace(explicitUrl) && IsSafeLoopbackHttpUrl(explicitUrl))
                {
                    urlsToTry.Add(explicitUrl);
                }

                string runtimeUrl = ReadRuntimeFrontendUrl(runtimeFile);
                if (!string.IsNullOrWhiteSpace(runtimeUrl))
                {
                    urlsToTry.Add(runtimeUrl);
                }

                urlsToTry.Add("http://127.0.0.1:3000");

                foreach (string candidate in urlsToTry)
                {
                    if (IsHealthEndpointOk(candidate, 1500))
                    {
                        LaunchDefaultBrowser(candidate);
                        Console.WriteLine("Opened BuilderCost Studio in default browser: " + candidate);
                        return 0;
                    }
                }

                if (noWaitIfStopped)
                {
                    string svcStatus = GetWindowsServiceStatus();
                    if (!string.Equals(svcStatus, "Running", StringComparison.OrdinalIgnoreCase) &&
                        !string.Equals(svcStatus, "StartPending", StringComparison.OrdinalIgnoreCase))
                    {
                        return 2;
                    }
                }

                if (DateTime.UtcNow >= deadline)
                {
                    return 1;
                }
                Thread.Sleep(500);
            }
        }

        public static void LaunchDefaultBrowser(string url)
        {
            if (!IsSafeLoopbackHttpUrl(url))
            {
                throw new ArgumentException("Refusing to launch non-loopback URL: " + url);
            }
            ProcessStartInfo psi = new ProcessStartInfo(url);
            psi.UseShellExecute = true;
            Process.Start(psi);
        }

        private static bool IsPython310Plus(string pythonExe)
        {
            if (string.IsNullOrWhiteSpace(pythonExe) || !File.Exists(pythonExe))
            {
                return false;
            }
            if (pythonExe.IndexOf(@"\Microsoft\WindowsApps\", StringComparison.OrdinalIgnoreCase) >= 0)
            {
                return false;
            }
            try
            {
                ProcessStartInfo psi = new ProcessStartInfo();
                psi.FileName = pythonExe;
                psi.Arguments = "-c \"import sys; raise SystemExit(0 if sys.version_info >= (3, 10) else 1)\"";
                psi.UseShellExecute = false;
                psi.CreateNoWindow = true;
                psi.RedirectStandardOutput = true;
                psi.RedirectStandardError = true;
                using (Process p = Process.Start(psi))
                {
                    if (p == null)
                    {
                        return false;
                    }
                    if (!p.WaitForExit(5000))
                    {
                        try { p.Kill(); } catch { }
                        return false;
                    }
                    return p.ExitCode == 0;
                }
            }
            catch
            {
                return false;
            }
        }

        private static IEnumerable<string> FindInPath(string exeName)
        {
            List<string> results = new List<string>();
            string pathEnv = Environment.GetEnvironmentVariable("PATH") ?? string.Empty;
            string[] parts = pathEnv.Split(new[] { ';' }, StringSplitOptions.RemoveEmptyEntries);
            foreach (string rawPart in parts)
            {
                string trimmed = rawPart.Trim().Trim('"');
                if (string.IsNullOrWhiteSpace(trimmed))
                {
                    continue;
                }
                try
                {
                    string candidate = Path.Combine(trimmed, exeName);
                    if (File.Exists(candidate))
                    {
                        results.Add(candidate);
                    }
                }
                catch
                {
                }
            }
            return results;
        }

        private static IEnumerable<string> FindPythonFromRegistry(RegistryHive hive)
        {
            List<string> found = new List<string>();
            RegistryView[] views = new[] { RegistryView.Registry64, RegistryView.Registry32 };
            foreach (RegistryView view in views)
            {
                try
                {
                    using (RegistryKey root = RegistryKey.OpenBaseKey(hive, view))
                    using (RegistryKey pyCore = root.OpenSubKey(@"SOFTWARE\Python\PythonCore"))
                    {
                        if (pyCore == null)
                        {
                            continue;
                        }
                        string[] subKeys = pyCore.GetSubKeyNames();
                        Array.Sort(subKeys, StringComparer.OrdinalIgnoreCase);
                        Array.Reverse(subKeys);
                        foreach (string ver in subKeys)
                        {
                            using (RegistryKey installPath = pyCore.OpenSubKey(ver + @"\InstallPath"))
                            {
                                if (installPath == null)
                                {
                                    continue;
                                }
                                string exePath = installPath.GetValue("ExecutablePath") as string;
                                if (!string.IsNullOrWhiteSpace(exePath))
                                {
                                    found.Add(exePath);
                                }
                                string dirPath = installPath.GetValue(null) as string;
                                if (!string.IsNullOrWhiteSpace(dirPath))
                                {
                                    found.Add(Path.Combine(dirPath, "python.exe"));
                                }
                            }
                        }
                    }
                }
                catch
                {
                }
            }
            return found;
        }

        private static string ReadRegistryString(RegistryHive hive, string subKey, string name)
        {
            RegistryView[] views = new[] { RegistryView.Registry64, RegistryView.Registry32 };
            foreach (RegistryView view in views)
            {
                try
                {
                    using (RegistryKey root = RegistryKey.OpenBaseKey(hive, view))
                    using (RegistryKey key = root.OpenSubKey(subKey))
                    {
                        if (key != null)
                        {
                            string val = key.GetValue(name) as string;
                            if (!string.IsNullOrWhiteSpace(val))
                            {
                                return val;
                            }
                        }
                    }
                }
                catch
                {
                }
            }
            return null;
        }

        private static void AddGlobCandidates(List<string> list, HashSet<string> seen, string parentDir, string dirPattern, string exeName)
        {
            if (string.IsNullOrWhiteSpace(parentDir) || !Directory.Exists(parentDir))
            {
                return;
            }
            try
            {
                string[] dirs = Directory.GetDirectories(parentDir, dirPattern);
                Array.Sort(dirs, StringComparer.OrdinalIgnoreCase);
                Array.Reverse(dirs);
                foreach (string d in dirs)
                {
                    AddCandidate(list, seen, Path.Combine(d, exeName));
                }
            }
            catch
            {
            }
        }

        private static void AddCandidate(List<string> list, HashSet<string> seen, string path)
        {
            if (string.IsNullOrWhiteSpace(path))
            {
                return;
            }
            string cleaned = path.Trim().Trim('"');
            if (cleaned.Length == 0)
            {
                return;
            }
            if (seen.Add(cleaned))
            {
                list.Add(cleaned);
            }
        }
    }

    internal sealed class BuilderCostSupervisor
    {
        private readonly string _installDir;
        private readonly string _programDataDir;
        private readonly string _dataDir;
        private readonly string _venvDir;
        private readonly string _logDir;
        private readonly string _runtimeFile;
        private readonly ServiceLogger _logger;
        private readonly ManualResetEventSlim _stopEvent = new ManualResetEventSlim(false);
        private readonly object _procLock = new object();

        private Thread _workerThread;
        private Process _childProc;
        private IntPtr _jobHandle = IntPtr.Zero;

        public BuilderCostSupervisor(bool mirrorToConsole)
        {
            _installDir = RuntimeDiscovery.ResolveInstallDir();
            _programDataDir = RuntimeDiscovery.ResolveProgramDataDir();
            _dataDir = Path.Combine(_programDataDir, "data");
            _venvDir = Path.Combine(_programDataDir, "venv");
            _logDir = Path.Combine(_programDataDir, "logs");
            _runtimeFile = RuntimeDiscovery.ResolveRuntimeFile();

            Directory.CreateDirectory(_programDataDir);
            Directory.CreateDirectory(_dataDir);
            Directory.CreateDirectory(_logDir);

            _logger = new ServiceLogger(_logDir, mirrorToConsole);
        }

        public void Start()
        {
            _stopEvent.Reset();
            _logger.Info(string.Format(
                "Starting {0} supervisor (InstallDir='{1}', ProgramData='{2}')",
                RuntimeDiscovery.WindowsServiceName,
                _installDir,
                _programDataDir));

            _workerThread = new Thread(RunSupervisorLoop);
            _workerThread.IsBackground = true;
            _workerThread.Name = "BuilderCostStudioSupervisor";
            _workerThread.Start();
        }

        public void Stop()
        {
            _logger.Info("Stop requested for " + RuntimeDiscovery.WindowsServiceName + "...");
            _stopEvent.Set();
            TerminateChildTree();

            if (_workerThread != null && _workerThread.IsAlive)
            {
                _workerThread.Join(TimeSpan.FromSeconds(10));
            }

            CleanupRuntimeFile();
            _logger.Info(RuntimeDiscovery.WindowsServiceName + " stopped cleanly.");
        }

        private void RunSupervisorLoop()
        {
            int consecutiveFailures = 0;
            string startPy = Path.Combine(_installDir, "start.py");

            while (!_stopEvent.IsSet)
            {
                if (!File.Exists(startPy))
                {
                    _logger.Error("Required launcher script not found: " + startPy);
                    if (_stopEvent.Wait(TimeSpan.FromSeconds(30)))
                    {
                        break;
                    }
                    continue;
                }

                string pythonExe = RuntimeDiscovery.FindPython310Plus();
                if (string.IsNullOrWhiteSpace(pythonExe))
                {
                    _logger.Error("Python 3.10+ executable not found. Install Python 3.10+ for all users and restart BuilderCostStudio.");
                    if (_stopEvent.Wait(TimeSpan.FromSeconds(30)))
                    {
                        break;
                    }
                    continue;
                }

                string nodeExe = RuntimeDiscovery.FindNodeExe();
                if (string.IsNullOrWhiteSpace(nodeExe))
                {
                    _logger.Error("Node.js 18+ executable not found. Install Node.js LTS and restart BuilderCostStudio.");
                    if (_stopEvent.Wait(TimeSpan.FromSeconds(30)))
                    {
                        break;
                    }
                    continue;
                }

                DateTime startedUtc = DateTime.UtcNow;
                int exitCode = RunStartPyOnce(pythonExe, nodeExe, startPy);

                if (_stopEvent.IsSet)
                {
                    break;
                }

                TimeSpan uptime = DateTime.UtcNow - startedUtc;
                if (uptime.TotalSeconds >= 60)
                {
                    consecutiveFailures = 0;
                }
                else
                {
                    consecutiveFailures++;
                }

                int backoffSec = Math.Min(30, 5 * Math.Max(1, consecutiveFailures));
                _logger.Warn(string.Format(
                    "start.py exited unexpectedly with code {0} after {1:F1}s; restarting in {2}s...",
                    exitCode,
                    uptime.TotalSeconds,
                    backoffSec));

                if (_stopEvent.Wait(TimeSpan.FromSeconds(backoffSec)))
                {
                    break;
                }
            }
        }

        private int RunStartPyOnce(string pythonExe, string nodeExe, string startPy)
        {
            ProcessStartInfo psi = new ProcessStartInfo();
            psi.FileName = pythonExe;
            psi.Arguments = string.Format("\"{0}\" --service --no-open --runtime-file \"{1}\"", startPy, _runtimeFile);
            psi.WorkingDirectory = _installDir;
            psi.UseShellExecute = false;
            psi.CreateNoWindow = true;
            psi.RedirectStandardOutput = true;
            psi.RedirectStandardError = true;

            string currentPath = Environment.GetEnvironmentVariable("PATH") ?? string.Empty;
            string pyDir = Path.GetDirectoryName(pythonExe) ?? string.Empty;
            string pyScriptsDir = Path.Combine(pyDir, "Scripts");
            string nodeDir = Path.GetDirectoryName(nodeExe) ?? string.Empty;
            string mergedPath = string.Join(";", new[] { pyDir, pyScriptsDir, nodeDir, currentPath });

            psi.EnvironmentVariables["PATH"] = mergedPath;
            psi.EnvironmentVariables["PYTHONUNBUFFERED"] = "1";
            psi.EnvironmentVariables["PYTHONIOENCODING"] = "utf-8";
            psi.EnvironmentVariables["PYTHONDONTWRITEBYTECODE"] = "1";
            psi.EnvironmentVariables["BUILDERCOST_DATA_DIR"] = _dataDir;
            psi.EnvironmentVariables["BUILDERCOST_VENV_DIR"] = _venvDir;
            psi.EnvironmentVariables["BUILDERCOST_LOG_DIR"] = _logDir;
            psi.EnvironmentVariables["BUILDERCOST_RUNTIME_FILE"] = _runtimeFile;

            _logger.Info(string.Format("Launching start.py using Python='{0}', Node='{1}'", pythonExe, nodeExe));

            Process proc = new Process();
            proc.StartInfo = psi;
            proc.EnableRaisingEvents = true;
            proc.OutputDataReceived += delegate(object sender, DataReceivedEventArgs e)
            {
                if (!string.IsNullOrEmpty(e.Data))
                {
                    _logger.Info(e.Data);
                }
            };
            proc.ErrorDataReceived += delegate(object sender, DataReceivedEventArgs e)
            {
                if (!string.IsNullOrEmpty(e.Data))
                {
                    _logger.Warn(e.Data);
                }
            };

            IntPtr job = NativeJobObject.CreateKillOnCloseJob();
            lock (_procLock)
            {
                if (_stopEvent.IsSet)
                {
                    NativeJobObject.Close(ref job);
                    proc.Dispose();
                    return 0;
                }
                _jobHandle = job;
                _childProc = proc;
            }

            try
            {
                if (!proc.Start())
                {
                    _logger.Error("Process.Start returned false for start.py");
                    return -1;
                }
                NativeJobObject.Assign(job, proc);
                proc.BeginOutputReadLine();
                proc.BeginErrorReadLine();

                while (!proc.WaitForExit(500))
                {
                    if (_stopEvent.IsSet)
                    {
                        TerminateChildTree();
                        proc.WaitForExit(5000);
                        break;
                    }
                }

                return proc.HasExited ? proc.ExitCode : 0;
            }
            catch (Exception ex)
            {
                _logger.Error("Exception running start.py: " + ex.Message);
                return -1;
            }
            finally
            {
                lock (_procLock)
                {
                    NativeJobObject.Close(ref _jobHandle);
                    if (object.ReferenceEquals(_childProc, proc))
                    {
                        _childProc = null;
                    }
                }
                try { proc.Dispose(); } catch { }
            }
        }

        private void TerminateChildTree()
        {
            Process target = null;
            int targetPid = -1;
            lock (_procLock)
            {
                target = _childProc;
                if (target != null)
                {
                    try { targetPid = target.Id; } catch { }
                }
                NativeJobObject.Close(ref _jobHandle);
            }

            if (targetPid > 0)
            {
                try
                {
                    ProcessStartInfo tk = new ProcessStartInfo("taskkill.exe", string.Format("/PID {0} /T /F", targetPid));
                    tk.UseShellExecute = false;
                    tk.CreateNoWindow = true;
                    using (Process p = Process.Start(tk))
                    {
                        if (p != null)
                        {
                            p.WaitForExit(5000);
                        }
                    }
                }
                catch
                {
                }
            }
        }

        private void CleanupRuntimeFile()
        {
            try
            {
                if (!string.IsNullOrWhiteSpace(_runtimeFile) && File.Exists(_runtimeFile))
                {
                    File.Delete(_runtimeFile);
                }
            }
            catch
            {
            }
        }
    }

    internal sealed class BuilderCostWindowsService : ServiceBase
    {
        private BuilderCostSupervisor _supervisor;

        public BuilderCostWindowsService()
        {
            ServiceName = RuntimeDiscovery.WindowsServiceName;
            CanStop = true;
            CanShutdown = true;
            AutoLog = true;
        }

        protected override void OnStart(string[] args)
        {
            // Non-blocking start ensures Windows SCM immediately transitions to RUNNING
            // without Error 1053 even during first-time Python venv provisioning.
            _supervisor = new BuilderCostSupervisor(false);
            _supervisor.Start();
        }

        protected override void OnStop()
        {
            RequestAdditionalTime(15000);
            if (_supervisor != null)
            {
                _supervisor.Stop();
                _supervisor = null;
            }
        }

        protected override void OnShutdown()
        {
            OnStop();
        }
    }

    internal static class Program
    {
        private static string JsonEscape(string value)
        {
            if (value == null)
            {
                return "null";
            }
            StringBuilder sb = new StringBuilder();
            sb.Append('"');
            foreach (char c in value)
            {
                switch (c)
                {
                    case '\\': sb.Append(@"\\"); break;
                    case '"': sb.Append("\\\""); break;
                    case '\r': sb.Append("\\r"); break;
                    case '\n': sb.Append("\\n"); break;
                    case '\t': sb.Append("\\t"); break;
                    default: sb.Append(c); break;
                }
            }
            sb.Append('"');
            return sb.ToString();
        }

        private static int RunCheckOnly()
        {
            string installDir = RuntimeDiscovery.ResolveInstallDir();
            string programData = RuntimeDiscovery.ResolveProgramDataDir();
            string pythonExe = RuntimeDiscovery.FindPython310Plus();
            string nodeExe = RuntimeDiscovery.FindNodeExe();
            bool startPy = File.Exists(Path.Combine(installDir, "start.py"));
            bool leanExe = File.Exists(Path.Combine(installDir, @"lean_validator\.lake\build\bin\buildercost_validator.exe"));
            string svcStatus = RuntimeDiscovery.GetWindowsServiceStatus();
            string liveUrl = RuntimeDiscovery.ReadRuntimeFrontendUrl(RuntimeDiscovery.ResolveRuntimeFile());

            Console.WriteLine("{");
            Console.WriteLine("  \"service_name\": " + JsonEscape(RuntimeDiscovery.WindowsServiceName) + ",");
            Console.WriteLine("  \"service_status\": " + JsonEscape(svcStatus) + ",");
            Console.WriteLine("  \"install_dir\": " + JsonEscape(installDir) + ",");
            Console.WriteLine("  \"program_data_dir\": " + JsonEscape(programData) + ",");
            Console.WriteLine("  \"python_exe\": " + JsonEscape(pythonExe) + ",");
            Console.WriteLine("  \"node_exe\": " + JsonEscape(nodeExe) + ",");
            Console.WriteLine("  \"start_py_exists\": " + (startPy ? "true" : "false") + ",");
            Console.WriteLine("  \"lean_exe_exists\": " + (leanExe ? "true" : "false") + ",");
            Console.WriteLine("  \"runtime_frontend_url\": " + JsonEscape(liveUrl));
            Console.WriteLine("}");

            return (!string.IsNullOrWhiteSpace(pythonExe) && !string.IsNullOrWhiteSpace(nodeExe) && startPy) ? 0 : 1;
        }

        private static int RunConsoleMode(int exitAfterSeconds)
        {
            BuilderCostSupervisor supervisor = new BuilderCostSupervisor(true);
            ManualResetEventSlim exitSignal = new ManualResetEventSlim(false);
            Console.CancelKeyPress += delegate(object sender, ConsoleCancelEventArgs e)
            {
                e.Cancel = true;
                exitSignal.Set();
            };

            supervisor.Start();
            if (exitAfterSeconds > 0)
            {
                exitSignal.Wait(TimeSpan.FromSeconds(exitAfterSeconds));
            }
            else
            {
                exitSignal.Wait();
            }
            supervisor.Stop();
            return 0;
        }

        public static int Main(string[] args)
        {
            if (args != null && args.Length > 0)
            {
                bool openBrowser = false;
                bool checkOnly = false;
                bool consoleMode = false;
                bool serviceStatus = false;
                bool uninstallLegacyPerUser = false;
                bool noWaitIfStopped = false;
                int waitSeconds = 180;
                int exitAfterSeconds = 0;
                string explicitUrl = null;

                for (int i = 0; i < args.Length; i++)
                {
                    string a = args[i];
                    if (string.Equals(a, "--open-browser", StringComparison.OrdinalIgnoreCase))
                    {
                        openBrowser = true;
                    }
                    else if (string.Equals(a, "--check-only", StringComparison.OrdinalIgnoreCase))
                    {
                        checkOnly = true;
                    }
                    else if (string.Equals(a, "--console", StringComparison.OrdinalIgnoreCase))
                    {
                        consoleMode = true;
                    }
                    else if (string.Equals(a, "--service-status", StringComparison.OrdinalIgnoreCase))
                    {
                        serviceStatus = true;
                    }
                    else if (string.Equals(a, "--uninstall-legacy-per-user", StringComparison.OrdinalIgnoreCase))
                    {
                        uninstallLegacyPerUser = true;
                    }
                    else if (string.Equals(a, "--no-wait-if-stopped", StringComparison.OrdinalIgnoreCase))
                    {
                        noWaitIfStopped = true;
                    }
                    else if (string.Equals(a, "--wait-seconds", StringComparison.OrdinalIgnoreCase) && i + 1 < args.Length)
                    {
                        int parsed;
                        if (int.TryParse(args[++i], out parsed) && parsed > 0)
                        {
                            waitSeconds = parsed;
                        }
                    }
                    else if (string.Equals(a, "--exit-after-seconds", StringComparison.OrdinalIgnoreCase) && i + 1 < args.Length)
                    {
                        int parsed;
                        if (int.TryParse(args[++i], out parsed) && parsed > 0)
                        {
                            exitAfterSeconds = parsed;
                        }
                    }
                    else if (string.Equals(a, "--url", StringComparison.OrdinalIgnoreCase) && i + 1 < args.Length)
                    {
                        explicitUrl = args[++i];
                    }
                }

                if (checkOnly)
                {
                    return RunCheckOnly();
                }
                if (serviceStatus)
                {
                    Console.WriteLine(RuntimeDiscovery.GetWindowsServiceStatus());
                    return 0;
                }
                if (uninstallLegacyPerUser)
                {
                    return RuntimeDiscovery.UninstallLegacyPerUserInstallations();
                }
                if (openBrowser)
                {
                    return RuntimeDiscovery.OpenBrowserWhenReady(waitSeconds, noWaitIfStopped, explicitUrl);
                }
                if (consoleMode)
                {
                    return RunConsoleMode(exitAfterSeconds);
                }
            }

            ServiceBase.Run(new ServiceBase[] { new BuilderCostWindowsService() });
            return 0;
        }
    }
}
