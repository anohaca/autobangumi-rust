import AppKit
import Foundation
import ServiceManagement

final class AppDelegate: NSObject, NSApplicationDelegate {
    private let fileManager = FileManager.default
    private let applicationSupportURL: URL
    private let resourcesURL: URL
    private var backendProcess: Process?
    private var backendOutputPipe: Pipe?
    private var launcherLog: FileHandle?
    private var statusItem: NSStatusItem?
    private weak var autoStartMenuItem: NSMenuItem?
    private var terminationRequested = false
    private let logLock = NSLock()
    private let autoStartPreferenceKey = "autoStartEnabled"

    override init() {
        if let overridePath = ProcessInfo.processInfo.environment["AB_APP_DATA_DIR"],
           !overridePath.isEmpty {
            applicationSupportURL = URL(fileURLWithPath: overridePath, isDirectory: true)
        } else {
            let home = FileManager.default.homeDirectoryForCurrentUser
            applicationSupportURL = home
                .appendingPathComponent("Library", isDirectory: true)
                .appendingPathComponent("Application Support", isDirectory: true)
                .appendingPathComponent("AutoBangumi", isDirectory: true)
        }
        resourcesURL = Bundle.main.resourceURL ?? URL(fileURLWithPath: "/")
        super.init()
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.accessory)
        installStatusItem()
        configureAutoStart()

        do {
            try prepareRuntimeDirectories()
            try startBackend()
            waitForBackendAndOpenWebUI()
        } catch {
            log("启动失败：\(error.localizedDescription)")
        }
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let process = backendProcess, process.isRunning else {
            return .terminateNow
        }

        terminationRequested = true
        process.terminate()

        DispatchQueue.global(qos: .utility).async { [weak self, weak process] in
            process?.waitUntilExit()
            DispatchQueue.main.async {
                self?.backendProcess = nil
                NSApp.reply(toApplicationShouldTerminate: true)
            }
        }

        return .terminateLater
    }

    func applicationWillTerminate(_ notification: Notification) {
        backendOutputPipe?.fileHandleForReading.readabilityHandler = nil
        try? launcherLog?.close()
        launcherLog = nil
    }

    @objc private func openWebUIAction() {
        guard let url = URL(string: "http://127.0.0.1:\(webUIPort)") else {
            return
        }
        NSWorkspace.shared.open(url)
    }

    @objc private func restartBackendAction() {
        stopBackend {
            do {
                self.terminationRequested = false
                try self.startBackend()
                self.waitForBackendAndOpenWebUI()
            } catch {
                self.log("重启失败：\(error.localizedDescription)")
            }
        }
    }

    @objc private func quitAction() {
        NSApp.terminate(nil)
    }

    @objc private func toggleAutoStartAction() {
        let service = SMAppService.mainApp

        do {
            if service.status == .enabled {
                try service.unregister()
                UserDefaults.standard.set(false, forKey: autoStartPreferenceKey)
                log("已关闭开机自动启动")
            } else {
                try service.register()
                UserDefaults.standard.set(true, forKey: autoStartPreferenceKey)
                log("已开启开机自动启动")
            }
        } catch {
            log("设置开机自动启动失败：\(error.localizedDescription)")
        }

        updateAutoStartMenuItem()
    }

    private var backendURL: URL {
        resourcesURL.appendingPathComponent("autobangumi-backend", isDirectory: false)
    }

    private var frontendURL: URL {
        resourcesURL.appendingPathComponent("dist", isDirectory: true)
    }

    private var webUIPort: Int {
        if let rawPort = ProcessInfo.processInfo.environment["AB_WEBUI_PORT"],
           let port = Int(rawPort),
           (1...65_535).contains(port) {
            return port
        }

        let configURL = applicationSupportURL
            .appendingPathComponent("config", isDirectory: true)
            .appendingPathComponent("config.json", isDirectory: false)
        guard let data = try? Data(contentsOf: configURL),
              let root = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let program = root["program"] as? [String: Any],
              let rawPort = program["webui_port"] as? NSNumber else {
            return 7892
        }

        let port = rawPort.intValue
        return (1...65_535).contains(port) ? port : 7892
    }

    private func prepareRuntimeDirectories() throws {
        try fileManager.createDirectory(
            at: applicationSupportURL.appendingPathComponent("config", isDirectory: true),
            withIntermediateDirectories: true
        )
        try fileManager.createDirectory(
            at: applicationSupportURL.appendingPathComponent("data", isDirectory: true),
            withIntermediateDirectories: true
        )

        let supportFrontendURL = applicationSupportURL
            .appendingPathComponent("dist", isDirectory: true)
        if !fileManager.fileExists(atPath: supportFrontendURL.path),
           let values = try? supportFrontendURL.resourceValues(forKeys: [.isSymbolicLinkKey]),
           values.isSymbolicLink == true {
            try fileManager.removeItem(at: supportFrontendURL)
        }
        if !fileManager.fileExists(atPath: supportFrontendURL.path) {
            try fileManager.createSymbolicLink(at: supportFrontendURL, withDestinationURL: frontendURL)
        }

        let logURL = applicationSupportURL
            .appendingPathComponent("data", isDirectory: true)
            .appendingPathComponent("launcher.log", isDirectory: false)
        if !fileManager.fileExists(atPath: logURL.path) {
            fileManager.createFile(atPath: logURL.path, contents: nil)
        }
        launcherLog = try FileHandle(forWritingTo: logURL)
        try launcherLog?.seekToEnd()
    }

    private func startBackend() throws {
        guard fileManager.isExecutableFile(atPath: backendURL.path) else {
            throw LauncherError.backendMissing(backendURL.path)
        }

        let process = Process()
        process.executableURL = backendURL
        process.currentDirectoryURL = applicationSupportURL
        process.environment = ProcessInfo.processInfo.environment

        let pipe = Pipe()
        process.standardOutput = pipe
        process.standardError = pipe
        pipe.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let data = handle.availableData
            guard !data.isEmpty else {
                return
            }
            self?.appendLogData(data)
        }

        process.terminationHandler = { [weak self] process in
            DispatchQueue.main.async {
                self?.log("后端进程结束，退出码：\(process.terminationStatus)")
                if self?.terminationRequested == false {
                    self?.log("后端非预期退出，可从菜单栏选择重启。")
                }
            }
        }

        try process.run()
        backendProcess = process
        backendOutputPipe = pipe
        log("后端已启动，PID：\(process.processIdentifier)")
    }

    private func stopBackend(completion: @escaping () -> Void) {
        guard let process = backendProcess, process.isRunning else {
            backendProcess = nil
            completion()
            return
        }

        process.terminate()
        DispatchQueue.global(qos: .utility).async { [weak self, weak process] in
            process?.waitUntilExit()
            DispatchQueue.main.async {
                self?.backendProcess = nil
                completion()
            }
        }
    }

    private func waitForBackendAndOpenWebUI(attempt: Int = 0) {
        guard !terminationRequested, attempt < 30 else {
            return
        }

        guard let url = URL(string: "http://127.0.0.1:\(webUIPort)") else {
            return
        }

        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.timeoutInterval = 1
        URLSession.shared.dataTask(with: request) { [weak self] _, response, _ in
            if let response = response as? HTTPURLResponse,
               (200...499).contains(response.statusCode) {
                DispatchQueue.main.async {
                    self?.openWebUIAction()
                }
                return
            }

            DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
                self?.waitForBackendAndOpenWebUI(attempt: attempt + 1)
            }
        }.resume()
    }

    private func installStatusItem() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        item.button?.title = "AB"
        item.button?.toolTip = "AutoBangumi"

        let menu = NSMenu()
        menu.addItem(menuItem("打开 WebUI", action: #selector(openWebUIAction)))
        menu.addItem(menuItem("重启后端", action: #selector(restartBackendAction)))
        let autoStartItem = menuItem("开机自动启动", action: #selector(toggleAutoStartAction))
        menu.addItem(autoStartItem)
        autoStartMenuItem = autoStartItem
        menu.addItem(.separator())
        menu.addItem(menuItem("退出 AutoBangumi", action: #selector(quitAction)))
        item.menu = menu
        statusItem = item
    }

    private func configureAutoStart() {
        let defaults = UserDefaults.standard
        if defaults.object(forKey: autoStartPreferenceKey) == nil {
            defaults.set(true, forKey: autoStartPreferenceKey)
        }

        guard defaults.bool(forKey: autoStartPreferenceKey) else {
            updateAutoStartMenuItem()
            return
        }

        let service = SMAppService.mainApp
        if service.status == .notRegistered {
            do {
                try service.register()
            } catch {
                log("默认开启开机自动启动失败：\(error.localizedDescription)")
            }
        }
        updateAutoStartMenuItem()
    }

    private func updateAutoStartMenuItem() {
        autoStartMenuItem?.state = SMAppService.mainApp.status == .enabled ? .on : .off
    }

    private func menuItem(_ title: String, action: Selector) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: "")
        item.target = self
        return item
    }

    private func appendLogData(_ data: Data) {
        logLock.lock()
        defer { logLock.unlock() }
        try? launcherLog?.write(contentsOf: data)
    }

    private func log(_ message: String) {
        let line = "[\(ISO8601DateFormatter().string(from: Date()))] \(message)\n"
        appendLogData(Data(line.utf8))
    }
}

private enum LauncherError: LocalizedError {
    case backendMissing(String)

    var errorDescription: String? {
        switch self {
        case let .backendMissing(path):
            return "找不到可执行的后端：\(path)"
        }
    }
}

let application = NSApplication.shared
let delegate = AppDelegate()
application.delegate = delegate
application.run()
