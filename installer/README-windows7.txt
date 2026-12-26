ProxyFilterGUI 命令行版（Windows 7 SP1 / 8.1，64 位与 32 位）

这是命令行版，没有图形窗口。图形界面需要 Windows 10 1803 或更高版本。
尚未在真实的 Windows 7 / 8.1 电脑上验证过。

系统要求
  Windows 7 需要 SP1，并装好 SHA-2 签名支持更新（KB4474419），否则驱动可能无法加载。
  32 位电脑的处理器需支持 SSE2。

用法（在本目录打开命令提示符；安装版点开始菜单里的 ProxyFilterGUI）
  proxyfilter.exe --help
  proxyfilter.exe config import 配置.json --data-dir data
  proxyfilter.exe --headless --data-dir data
先在新电脑的图形版里配置并导出，再到旧电脑导入。
不要对空目录直接用 --headless：新配置默认使用 TUN，会创建虚拟网卡并修改路由。
TUN 和 WinDivert 需要以管理员身份运行。完整说明见 agent-readme.md。

--------------------------------------------------------------------------------

ProxyFilterGUI command line (Windows 7 SP1 / 8.1, 64-bit and 32-bit)

This is the command line version, with no window. The graphical app needs Windows 10
1803 or later.
It has not yet been verified on a real Windows 7 or 8.1 computer.

Requirements
  Windows 7 needs SP1 and the SHA-2 code signing update (KB4474419), or the
  drivers may not load. 32-bit computers need a processor with SSE2.

Usage (open a command prompt in this folder; installed copies: the ProxyFilterGUI
Start menu entry)
  proxyfilter.exe --help
  proxyfilter.exe config import profile.json --data-dir data
  proxyfilter.exe --headless --data-dir data
Configure and export in the graphical app on a newer computer, then import here.
Do not run --headless on an empty folder: a new profile defaults to TUN, which
creates a virtual adapter and changes routes.
TUN and WinDivert need an administrator. See agent-readme.md for the rest.
