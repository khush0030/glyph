import Foundation
import AppKit
import ApplicationServices
import SpeakerLogic

// Zoom / Microsoft Teams desktop speaker names via the Accessibility API
// (no screen recording, no OCR).
//
//   audiocap --speakers          poll the meeting windows every 400 ms; print
//                                JSON lines on STDOUT:
//     {"evt":"speaker","t":<epoch ms>,"name":"…","self":bool,"app":"zoom|teams"}
//     {"evt":"participants","names":[…],"app":"zoom|teams"}
//     {"evt":"status","ax":"granted|denied","apps":[…]}
//   audiocap --dump-ax zoom|teams  print the AX tree of that app's windows
//                                (for calibrating SpeakerLogic on a real call)
//
// Tree walking is here; the decisions (what is a name, who is speaking) are in
// the SpeakerLogic target, unit-tested on fixtures.
enum Speakers {
    static let pollInterval: TimeInterval = 0.4
    static let maxNodes = 4000
    static let maxDepth = 40

    static func axTrusted(prompt: Bool) -> Bool {
        let key = kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String
        return AXIsProcessTrustedWithOptions([key: prompt] as CFDictionary)
    }

    static func runningApps(_ app: MeetingApp) -> [NSRunningApplication] {
        app.bundleIDs.flatMap { NSRunningApplication.runningApplications(withBundleIdentifier: $0) }
    }

    static func out(_ obj: [String: Any]) {
        guard let d = try? JSONSerialization.data(withJSONObject: obj, options: [.sortedKeys]),
              let s = String(data: d, encoding: .utf8) else { return }
        FileHandle.standardOutput.write((s + "\n").data(using: .utf8)!)
    }

    static func nowMs() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    // ---- AX snapshot -------------------------------------------------------

    static func attr(_ el: AXUIElement, _ name: String) -> CFTypeRef? {
        var v: CFTypeRef?
        return AXUIElementCopyAttributeValue(el, name as CFString, &v) == .success ? v : nil
    }

    static func str(_ el: AXUIElement, _ name: String) -> String {
        guard let v = attr(el, name) else { return "" }
        if let s = v as? String { return s }
        if let n = v as? NSNumber, CFGetTypeID(v) != CFBooleanGetTypeID() { return n.stringValue }
        return ""
    }

    static func snapshot(_ el: AXUIElement, depth: Int = 0, budget: inout Int) -> AXNode {
        budget -= 1
        var node = AXNode(
            role: str(el, kAXRoleAttribute), subrole: str(el, kAXSubroleAttribute),
            title: str(el, kAXTitleAttribute), desc: str(el, kAXDescriptionAttribute),
            value: str(el, kAXValueAttribute), help: str(el, kAXHelpAttribute),
            identifier: str(el, kAXIdentifierAttribute))
        guard depth < maxDepth, budget > 0,
              let kids = attr(el, kAXChildrenAttribute) as? [AXUIElement] else { return node }
        for k in kids {
            if budget <= 0 { break }
            node.children.append(snapshot(k, depth: depth + 1, budget: &budget))
        }
        return node
    }

    /// One root holding every window of the app's running instances.
    static func windows(_ app: MeetingApp) -> AXNode? {
        let apps = runningApps(app)
        guard !apps.isEmpty else { return nil }
        var root = AXNode(role: "AXApplication", title: app.rawValue)
        var budget = maxNodes
        for a in apps {
            let el = AXUIElementCreateApplication(a.processIdentifier)
            AXUIElementSetMessagingTimeout(el, 0.25)
            // Electron / WebView apps expose their web content tree only when
            // asked (Teams); harmless elsewhere.
            AXUIElementSetAttributeValue(el, "AXManualAccessibility" as CFString, kCFBooleanTrue)
            AXUIElementSetAttributeValue(el, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue)
            guard let wins = attr(el, kAXWindowsAttribute) as? [AXUIElement] else { continue }
            for w in wins where budget > 0 {
                root.children.append(snapshot(w, budget: &budget))
            }
        }
        return root
    }

    // ---- modes ---------------------------------------------------------------

    static func run() -> Never {
        Log.status("speakers mode")
        var trusted = axTrusted(prompt: false)
        out(["evt": "status", "ax": trusted ? "granted" : "denied",
             "apps": MeetingApp.allCases.filter { !runningApps($0).isEmpty }.map(\.rawValue)])
        var trackers: [MeetingApp: SpeakerTracker] = [:]
        var lastParticipants: [MeetingApp: [String]] = [:]
        var ticks = 0
        let timer = Timer(timeInterval: pollInterval, repeats: true) { _ in
            ticks += 1
            if !trusted {
                // Re-check every ~5 s so granting mid-call starts working.
                if ticks % 12 == 0, axTrusted(prompt: false) {
                    trusted = true
                    out(["evt": "status", "ax": "granted"])
                }
                return
            }
            for app in MeetingApp.allCases {
                guard let tree = windows(app) else { continue }
                let obs = SpeakerParser.analyze(tree, app: app)
                let names = obs.participants.map(\.name).sorted()
                if !names.isEmpty, names != lastParticipants[app] {
                    lastParticipants[app] = names
                    out(["evt": "participants", "names": names, "app": app.rawValue])
                }
                var tr = trackers[app] ?? SpeakerTracker()
                if let e = tr.update(obs, now: nowMs()) {
                    out(["evt": "speaker", "t": e.t, "name": e.person.name,
                         "self": e.person.isSelf, "app": app.rawValue])
                }
                trackers[app] = tr
            }
        }
        RunLoop.main.add(timer, forMode: .common)
        RunLoop.main.run()
        exit(0)
    }

    static func dump(_ which: String?) -> Never {
        guard let which, let app = MeetingApp(rawValue: which) else {
            Log.error("usage: audiocap --dump-ax zoom|teams")
            exit(2)
        }
        guard axTrusted(prompt: true) else {
            print("Accessibility permission missing: allow this app (or Terminal) in System Settings > Privacy & Security > Accessibility, then retry.")
            exit(1)
        }
        guard let tree = windows(app) else {
            print("\(app.rawValue) is not running")
            exit(1)
        }
        func show(_ n: AXNode, _ d: Int) {
            var parts = [n.role]
            if !n.subrole.isEmpty { parts.append("sub=\(n.subrole)") }
            if !n.identifier.isEmpty { parts.append("id=\(n.identifier.debugDescription)") }
            if !n.title.isEmpty { parts.append("title=\(n.title.debugDescription)") }
            if !n.desc.isEmpty { parts.append("desc=\(n.desc.debugDescription)") }
            if !n.value.isEmpty { parts.append("value=\(n.value.debugDescription)") }
            if !n.help.isEmpty { parts.append("help=\(n.help.debugDescription)") }
            print(String(repeating: "  ", count: d) + parts.joined(separator: " "))
            for c in n.children { show(c, d + 1) }
        }
        show(tree, 0)
        let o = SpeakerParser.analyze(tree, app: app)
        print("\n# parsed participants: \(o.participants.map { $0.name + ($0.isSelf ? " (self)" : "") })")
        print("# parsed speaking now: \(o.speaking.map(\.name))")
        exit(0)
    }
}
