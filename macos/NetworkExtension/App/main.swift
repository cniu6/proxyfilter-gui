// ProxyFilterApp: the main executable of ProxyFilterGUI.app.
//
//   ProxyFilterApp                 starts the ProxyFilter GUI (Contents/MacOS/proxyfilter)
//   ProxyFilterApp ne start        reads {"port","token","pid"} on stdin, installs the system
//                                  extension if needed and starts the transparent proxy
//   ProxyFilterApp ne stop         stops the proxy (the extension stays installed)
//   ProxyFilterApp ne status       prints connected / connecting / disconnected / not-configured
//   ProxyFilterApp ne uninstall    stops, removes the configuration and the extension
//
// System extension activation and the proxy configuration must come from the
// bundle's main executable, which is why the Rust GUI calls back into this.

import Foundation

let args = CommandLine.arguments
if args.count >= 3, args[1] == "ne" {
    let control = ProxyControl()
    switch args[2] {
    case "start": control.start()
    case "stop": control.stop()
    case "status": control.status()
    case "uninstall": control.uninstall()
    default: ProxyControl.fail("未知命令 / Unknown command", code: 64)
    }
    dispatchMain()
}

// No subcommand: hand the process over to the GUI, keeping our arguments.
let gui = Bundle.main.bundleURL.appendingPathComponent("Contents/MacOS/proxyfilter").path
var argv: [UnsafeMutablePointer<CChar>?] = [strdup(gui)] + args.dropFirst().map { strdup($0) } + [nil]
execv(gui, &argv)
FileHandle.standardError.write("无法启动，请检查应用完整性 / Could not start ProxyFilterGUI. Check the app bundle.\n".data(using: .utf8)!)
exit(1)
