ProxyFilterGUI（Windows 7 SP1 / 8.1，64 位与 32 位）

这个版本的界面和图形版一样，只是显示在 Google Chrome 或 Microsoft Edge 的
独立窗口里。原生窗口需要 Windows 10 1803 或更高版本。
尚未在真实的 Windows 7 / 8.1 电脑上验证过。

带浏览器的安装包
  文件名是 windows7-x86-setup.exe 或 windows7-x64-setup.exe 的安装包自带一个浏览器
  （Supermium，开源 Chromium），不用另装 Chrome。它只用来显示本程序的界面，
  只能访问本机，因此界面里的外部链接打不开。

系统要求（不带浏览器的版本）
  Google Chrome 109 或 Microsoft Edge 109（这是 Windows 7/8 支持的最后版本）。
  Windows 7 需要 SP1，并装好 SHA-2 签名支持更新（KB4474419），否则驱动可能无法加载。
  32 位电脑的处理器需支持 SSE2。

用法
  双击 proxyfilter.exe（安装版点开始菜单里的 ProxyFilterGUI）。
  任务栏右下角有 ProxyFilterGUI 图标：单击打开窗口，右键可退出。
  关闭窗口后程序留在图标里；在设置里关掉“关闭窗口时最小化到托盘”后，关窗口即退出。
  没有装 Chrome 或 Edge 时会弹出说明，装好后点图标即可打开。
  TUN 和 WinDivert 需要右键“以管理员身份运行”。
  命令行照常可用：proxyfilter.exe --help。完整说明见 agent-readme.md。

--------------------------------------------------------------------------------

ProxyFilterGUI (Windows 7 SP1 / 8.1, 64-bit and 32-bit)

The same interface as the graphical app, shown in a window of Google Chrome or
Microsoft Edge. The native window needs Windows 10 1803 or later.
It has not yet been verified on a real Windows 7 or 8.1 computer.

Installer with a browser
  The installers named windows7-x86-setup.exe and windows7-x64-setup.exe carry a
  browser (Supermium, open-source Chromium), so Chrome is not needed. It only
  shows this program's window and can reach this computer only, so links to
  other sites in the window do not open.

Requirements (without the bundled browser)
  Google Chrome 109 or Microsoft Edge 109 (the last versions for Windows 7 and 8).
  Windows 7 needs SP1 and the SHA-2 code signing update (KB4474419), or the
  drivers may not load. 32-bit computers need a processor with SSE2.

Usage
  Run proxyfilter.exe (installed copies: ProxyFilterGUI in the Start menu).
  A ProxyFilterGUI icon sits next to the clock: click it for the window,
  right-click it to quit. Closing the window leaves the program there; turn off
  keeping it on close in Settings to have closing quit instead. Without Chrome
  or Edge a message says what to install.
  TUN and WinDivert need "Run as administrator".
  The command line works as usual: proxyfilter.exe --help. See agent-readme.md.
