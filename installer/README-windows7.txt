ProxyFilterGUI（Windows 7 SP1 / 8.1，64 位与 32 位）

这个版本的界面和图形版一样，只是显示在 Google Chrome 或 Microsoft Edge 的
独立窗口里。原生窗口需要 Windows 10 1803 或更高版本。
尚未在真实的 Windows 7 / 8.1 电脑上验证过。

系统要求
  Google Chrome 109 或 Microsoft Edge 109（这是 Windows 7/8 支持的最后版本）。
  Windows 7 需要 SP1，并装好 SHA-2 签名支持更新（KB4474419），否则驱动可能无法加载。
  32 位电脑的处理器需支持 SSE2。

用法
  双击 proxyfilter.exe（安装版点开始菜单里的 ProxyFilterGUI）。
  关闭窗口：没有在代理时程序随之退出；正在代理时继续在后台运行，再次打开
  即可看到窗口。要彻底退出，点“设置 > 关于 > 退出 ProxyFilterGUI”。
  没有托盘图标。
  TUN 和 WinDivert 需要右键“以管理员身份运行”。
  命令行照常可用：proxyfilter.exe --help。完整说明见 agent-readme.md。

--------------------------------------------------------------------------------

ProxyFilterGUI (Windows 7 SP1 / 8.1, 64-bit and 32-bit)

The same interface as the graphical app, shown in a window of Google Chrome or
Microsoft Edge. The native window needs Windows 10 1803 or later.
It has not yet been verified on a real Windows 7 or 8.1 computer.

Requirements
  Google Chrome 109 or Microsoft Edge 109 (the last versions for Windows 7 and 8).
  Windows 7 needs SP1 and the SHA-2 code signing update (KB4474419), or the
  drivers may not load. 32-bit computers need a processor with SSE2.

Usage
  Run proxyfilter.exe (installed copies: ProxyFilterGUI in the Start menu).
  Closing the window ends the program unless it is carrying traffic; then it
  stays in the background and running it again brings the window back. To quit,
  use Settings > About > Exit ProxyFilterGUI. There is no tray icon.
  TUN and WinDivert need "Run as administrator".
  The command line works as usual: proxyfilter.exe --help. See agent-readme.md.
