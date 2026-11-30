using System;
using System.Text;
using System.Windows.Forms;

namespace TzCadViewer
{
    internal static class Program
    {
        [STAThread]
        static void Main(string[] args)
        {
            // .NET 8 默认不加载 GBK/GB18030，图纸里的中文图层名会变乱码。
            Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);

            if (args.Length > 0 && args[0] == "--verify")
            {
                Environment.ExitCode = Verification.RunAsync(args.Skip(1).ToArray()).GetAwaiter().GetResult();
                return;
            }

            ApplicationConfiguration.Initialize();
            Application.EnableVisualStyles();
            Application.SetCompatibleTextRenderingDefault(false);
            if (args.Length == 3 && args[0] == "--ui-smoke")
            {
                using var form = new MainForm(Array.Empty<string>());
                form.Shown += async (_, _) => await form.RunSmokeAsync(args[1], args[2]);
                Application.Run(form);
                return;
            }
            Application.Run(new MainForm(args));
        }
    }
}
