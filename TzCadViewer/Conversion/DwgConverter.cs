using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Text;

namespace TzCadViewer.Conversion
{
    /// <summary>
    /// DWG → DXF 转换器：以独立进程调用 LibreDWG 的 dwg2dxf.exe。
    ///
    /// 兼容保留的独立进程转换路径；新版 DWG 主路径使用 DrawingLoader / JSON。
    /// 第三方组件及许可证见仓库 THIRD_PARTY_NOTICES.md。
    /// 工具放程序目录下的 libredwg\ 子目录，或从 PATH / 环境变量 TZCAD_LIBREDWG 找。
    /// </summary>
    public class DwgConverter
    {
        public class ConvertResult
        {
            public bool Success;
            public string DxfPath;
            public string Error;
            public string Log;
            public double ElapsedMs;
        }

        private readonly string _toolDir;

        public DwgConverter(string toolDir = null)
        {
            _toolDir = toolDir ?? ResolveToolDir();
        }

        /// <summary>找到 dwg2dxf.exe 所在目录。优先程序目录 libredwg，再环境变量，再 PATH。</summary>
        public static string ResolveToolDir()
        {
            string appDir = AppDomain.CurrentDomain.BaseDirectory;
            string local = Path.Combine(appDir, "libredwg");
            if (File.Exists(Path.Combine(local, "dwg2dxf.exe"))) return local;
            if (File.Exists(Path.Combine(appDir, "dwg2dxf.exe"))) return appDir;

            string env = Environment.GetEnvironmentVariable("TZCAD_LIBREDWG");
            if (!string.IsNullOrEmpty(env) && File.Exists(Path.Combine(env, "dwg2dxf.exe"))) return env;

            var pathVar = Environment.GetEnvironmentVariable("PATH") ?? "";
            foreach (var dir in pathVar.Split(Path.PathSeparator))
            {
                try
                {
                    if (File.Exists(Path.Combine(dir, "dwg2dxf.exe"))) return dir;
                }
                catch { }
            }
            return local; // 返回默认位置，Convert 会报清晰错误
        }

        public ConvertResult Convert(string dwgPath, string outputDxf = null)
        {
            var sw = Stopwatch.StartNew();
            var result = new ConvertResult();

            string exe = Path.Combine(_toolDir ?? "", "dwg2dxf.exe");
            if (!File.Exists(exe))
            {
                result.Error = $"未找到 dwg2dxf.exe（查找位置：{exe}）。请把 LibreDWG Windows 包解压到程序目录下的 libredwg\\ 文件夹。";
                return result;
            }
            if (!File.Exists(dwgPath))
            {
                result.Error = $"图纸文件不存在：{dwgPath}";
                return result;
            }

            string outPath = outputDxf ?? Path.Combine(Path.GetTempPath(),
                "tzcad_" + Path.GetFileNameWithoutExtension(dwgPath) + "_" + Guid.NewGuid().ToString("N").Substring(0, 8) + ".dxf");

            try
            {
                var psi = new ProcessStartInfo
                {
                    FileName = exe,
                    UseShellExecute = false,
                    RedirectStandardOutput = true,
                    RedirectStandardError = true,
                    CreateNoWindow = true,
                    StandardOutputEncoding = Encoding.UTF8,
                    StandardErrorEncoding = Encoding.UTF8
                };
                // LibreDWG CLI: dwg2dxf -y -o out.dxf in.dwg
                psi.ArgumentList.Add("-y");
                psi.ArgumentList.Add("-o");
                psi.ArgumentList.Add(outPath);
                psi.ArgumentList.Add(dwgPath);

                var sb = new StringBuilder();
                using (var proc = new Process { StartInfo = psi })
                {
                    proc.OutputDataReceived += (s, e) => { if (e.Data != null) sb.AppendLine(e.Data); };
                    proc.ErrorDataReceived += (s, e) => { if (e.Data != null) sb.AppendLine("[err] " + e.Data); };
                    proc.Start();
                    proc.BeginOutputReadLine();
                    proc.BeginErrorReadLine();
                    bool exited = proc.WaitForExit(120000); // 2 分钟上限
                    if (!exited)
                    {
                        try { proc.Kill(); } catch { }
                        result.Error = "LibreDWG 转换超时（>120秒），图纸可能过大或损坏。";
                        result.Log = sb.ToString();
                        sw.Stop(); result.ElapsedMs = sw.Elapsed.TotalMilliseconds;
                        return result;
                    }
                }

                result.Log = sb.ToString();
                if (File.Exists(outPath) && new FileInfo(outPath).Length > 0)
                {
                    result.Success = true;
                    result.DxfPath = outPath;
                }
                else
                {
                    result.Error = "LibreDWG 未生成 DXF。日志：" + Truncate(sb.ToString(), 500);
                }
            }
            catch (Exception ex)
            {
                result.Error = "转换异常：" + ex.Message;
            }

            sw.Stop();
            result.ElapsedMs = sw.Elapsed.TotalMilliseconds;
            return result;
        }

        /// <summary>读取图纸图层名列表（独立进程调 dwglayers）。</summary>
        public static List<string> ReadLayerNames(string toolDir, string dwgPath)
        {
            var names = new List<string>();
            string exe = Path.Combine(toolDir ?? "", "dwglayers.exe");
            if (!File.Exists(exe) || !File.Exists(dwgPath)) return names;
            try
            {
                var psi = new ProcessStartInfo
                {
                    FileName = exe, UseShellExecute = false, RedirectStandardOutput = true,
                    CreateNoWindow = true, StandardOutputEncoding = Encoding.UTF8
                };
                psi.ArgumentList.Add(dwgPath);
                using (var p = Process.Start(psi))
                {
                    if (p == null) return names;
                    string line;
                    while ((line = p.StandardOutput.ReadLine()) != null)
                        if (!string.IsNullOrWhiteSpace(line)) names.Add(line.Trim());
                    p.WaitForExit(30000);
                }
            }
            catch { }
            return names;
        }

        private static string Truncate(string s, int max)
        {
            return s == null ? "" : (s.Length > max ? s.Substring(0, max) + "…" : s);
        }
    }
}

