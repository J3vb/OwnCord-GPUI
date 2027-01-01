using System;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;

static class Program
{
    [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)]
    static extern void SetCurrentProcessExplicitAppUserModelID(string id);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern IntPtr CreateJobObject(IntPtr a, string n);
    [DllImport("kernel32.dll")] static extern bool AssignProcessToJobObject(IntPtr j, IntPtr p);
    [DllImport("kernel32.dll")] static extern IntPtr GetCurrentProcess();

    [STAThread]
    static void Main(string[] args)
    {
        if (args.Length == 0) args = File.ReadAllLines(Path.Combine(AppContext.BaseDirectory, "args.txt"));
        bool Has(string a) => args.Contains(a);
        string data = args[0];
        if (Has("aumid")) SetCurrentProcessExplicitAppUserModelID("com.owncord.probe");
        if (Has("job")) AssignProcessToJobObject(CreateJobObject(IntPtr.Zero, null), GetCurrentProcess());
        var form = new Form { Text = "Probe window", Width = 700, Height = 400, Left = 0, Top = 0, StartPosition = FormStartPosition.Manual };
        CoreWebView2Controller held = null;
        CoreWebView2CompositionController heldComposition = null;
        form.Shown += async (_, _) =>
        {
            try
            {
                var env = await CoreWebView2Environment.CreateAsync(null, data, new CoreWebView2EnvironmentOptions());
                var o = env.CreateCoreWebView2ControllerOptions();
                o.IsInPrivateModeEnabled = true;
                if (Has("composition"))
                {
                    heldComposition = await env.CreateCoreWebView2CompositionControllerAsync(form.Handle, o);
                    held = heldComposition;
                }
                else held = await env.CreateCoreWebView2ControllerAsync(form.Handle, o);
                held.Bounds = form.ClientRectangle;
                held.CoreWebView2.NavigateToString("<title>Probe page</title><h1>hello</h1>");
                if (Has("aumid-late")) SetCurrentProcessExplicitAppUserModelID("com.owncord.probe");
                File.WriteAllText(Path.Combine(data, "ready.txt"), "pid " + held.CoreWebView2.BrowserProcessId);
            }
            catch (Exception e) { Directory.CreateDirectory(data); File.WriteAllText(Path.Combine(data, "ready.txt"), e.ToString()); }
        };
        Application.Run(form);
    }
}
