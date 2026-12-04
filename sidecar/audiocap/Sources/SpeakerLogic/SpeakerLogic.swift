import Foundation

// Decision logic for `audiocap --speakers`: given a snapshot of a meeting
// app's accessibility tree, who is in the call and who is speaking now?
//
// The AX walking lives in the executable (Speakers.swift); everything here is
// pure so it can be tested on fixture trees. The patterns are best guesses
// from public descriptions of the Zoom / Teams UIs and MUST be calibrated
// against real trees captured with `audiocap --dump-ax zoom|teams` on a call.

public enum MeetingApp: String, CaseIterable, Sendable {
    case zoom, teams

    /// Bundle IDs per app (new Teams = com.microsoft.teams2).
    public var bundleIDs: [String] {
        switch self {
        case .zoom: return ["us.zoom.xos"]
        case .teams: return ["com.microsoft.teams2", "com.microsoft.teams"]
        }
    }
}

/// One node of an AX snapshot: only the text-bearing attributes we read.
public struct AXNode: Equatable, Sendable {
    public var role: String
    public var subrole: String
    public var title: String
    public var desc: String
    public var value: String
    public var help: String
    public var identifier: String
    public var children: [AXNode]

    public init(role: String = "", subrole: String = "", title: String = "", desc: String = "",
                value: String = "", help: String = "", identifier: String = "", children: [AXNode] = []) {
        self.role = role; self.subrole = subrole; self.title = title; self.desc = desc
        self.value = value; self.help = help; self.identifier = identifier; self.children = children
    }

    /// Non-empty text attributes of this node.
    public var texts: [String] {
        [title, desc, value, help].map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
    }

    public func walk(_ visit: (AXNode) -> Void) {
        visit(self)
        for c in children { c.walk(visit) }
    }
}

public struct Person: Hashable, Sendable {
    public var name: String
    public var isSelf: Bool
    public init(name: String, isSelf: Bool) { self.name = name; self.isSelf = isSelf }
}

/// What one poll of the window saw.
public struct Observation: Equatable, Sendable {
    public var participants: [Person] = []
    public var speaking: [Person] = []
    public init(participants: [Person] = [], speaking: [Person] = []) {
        self.participants = participants; self.speaking = speaking
    }
}

public enum SpeakerParser {
    /// UI strings that are never a person's name.
    static let uiWords: Set<String> = [
        "mute", "unmute", "muted", "unmuted", "start video", "stop video", "video", "share", "share screen",
        "chat", "participants", "people", "reactions", "react", "leave", "end", "more", "record", "apps",
        "security", "view", "gallery view", "speaker view", "camera", "mic", "microphone", "raise",
        "raise hand", "rooms", "whiteboard", "notes", "captions", "settings", "close", "minimize",
        "zoom", "zoom meeting", "microsoft teams", "meeting", "invite", "host", "co-host", "you", "me",
        "speaking", "talking", "active speaker", "in this meeting", "waiting room", "search",
    ]

    /// Markers meaning "this tile / row is the user themself".
    static let selfMarkers = ["(me)", "(you)", "(host, me)", "(co-host, me)", "(host,me)", ", me)", "(me,"]

    /// Status words that follow a name in a tile / row label ("Ana, Muted").
    static let statusWords = ["muted", "unmuted", "video on", "video off", "camera on", "camera off",
                              "speaking", "is speaking", "talking", "is talking", "active speaker",
                              "host", "co-host", "organizer", "presenter", "attendee", "guest",
                              "hand raised", "raised hand", "pinned", "spotlighted", "external",
                              "audio connected", "computer audio", "no audio"]

    /// Tidy a candidate name; nil when it isn't a plausible person name.
    public static func cleanName(_ raw: String) -> (name: String, isSelf: Bool)? {
        var s = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let low = s.lowercased()
        let isSelf = selfMarkers.contains { low.contains($0) }
        // Drop parentheticals: "Ana Shah (Host, me)" → "Ana Shah".
        if let i = s.firstIndex(of: "(") { s = String(s[..<i]) }
        s = s.trimmingCharacters(in: CharacterSet.whitespacesAndNewlines.union(CharacterSet(charactersIn: ",.:;-")))
        guard !s.isEmpty, s.count <= 60 else { return nil }
        let l = s.lowercased()
        if uiWords.contains(l) { return nil }
        if l.contains("http") || l.contains("@") && l.contains(" ") { return nil }
        if s.split(separator: " ").count > 6 { return nil }
        // At least one letter; not a pure number / time.
        guard s.unicodeScalars.contains(where: { CharacterSet.letters.contains($0) }) else { return nil }
        return (s, isSelf)
    }

    /// Split "Ana Shah, Muted, Video on" → ("Ana Shah", ["muted", "video on"]).
    static func splitLabel(_ text: String) -> (head: String, tags: [String]) {
        let parts = text.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }
        guard let head = parts.first else { return ("", []) }
        return (head, parts.dropFirst().map { $0.lowercased() })
    }

    static func hasStatusTag(_ tags: [String]) -> Bool {
        tags.contains { t in statusWords.contains { t == $0 || t.hasPrefix($0 + " ") } }
    }

    /// Speaking marker inside one text, returning the speaker's name.
    static func speakingName(in text: String, app: MeetingApp) -> String? {
        let low = text.lowercased()
        // Zoom: "Talking: Ana Shah" (also "Speaking: …").
        for prefix in ["talking:", "speaking:", "active speaker:"] {
            if let r = low.range(of: prefix) {
                let rest = text[r.upperBound...]
                let name = rest.split(separator: ",").first.map(String.init) ?? String(rest)
                return name
            }
        }
        // "Ana Shah is speaking" / "Ana Shah is talking".
        for suffix in [" is speaking", " is talking"] {
            if let r = low.range(of: suffix) {
                let head = String(text[..<r.lowerBound])
                return head.split(separator: ",").last.map(String.init) ?? head
            }
        }
        // Tile label with a speaking tag: "Ana Shah, Speaking, Muted".
        let (head, tags) = splitLabel(text)
        if tags.contains(where: { $0 == "speaking" || $0 == "talking" || $0 == "active speaker" || $0.hasPrefix("speaking") }) {
            return head
        }
        return nil
    }

    /// Analyse one snapshot of a meeting window.
    public static func analyze(_ root: AXNode, app: MeetingApp) -> Observation {
        var participants: [Person] = []
        var speaking: [Person] = []
        var seenP = Set<String>(), seenS = Set<String>()
        func addP(_ p: Person) { if seenP.insert(p.name.lowercased()).inserted { participants.append(p) } }
        func addS(_ p: Person) { if seenS.insert(p.name.lowercased()).inserted { speaking.append(p) } }

        root.walk { node in
            for text in node.texts {
                if text.count > 200 { continue }
                if let raw = speakingName(in: text, app: app), let c = cleanName(raw) {
                    let selfHint = c.isSelf || selfMarkers.contains { text.lowercased().contains($0) }
                    let p = Person(name: c.name, isSelf: selfHint)
                    addS(p); addP(p)
                    continue
                }
                // Participant tile / roster row: "Name, Muted" or "Name (me)".
                let (head, tags) = splitLabel(text)
                let low = text.lowercased()
                let rowish = ["AXRow", "AXCell", "AXGroup", "AXButton", "AXStaticText", "AXListItem"].contains(node.role)
                if rowish && (hasStatusTag(tags) || selfMarkers.contains { low.contains($0) }),
                   let c = cleanName(head + (selfMarkers.contains { low.contains($0) } ? " (me)" : "")) {
                    addP(Person(name: c.name, isSelf: c.isSelf))
                }
            }
        }
        return Observation(participants: participants, speaking: speaking)
    }
}

/// Turns per-poll observations into speaker-change events.
public struct SpeakerTracker {
    public struct Event: Equatable, Sendable {
        public var t: Int64
        public var person: Person
    }

    public private(set) var current: Person?
    private var lastEmit: Int64 = 0
    private var candidate: Person?
    private var candidateSince: Int64 = 0
    /// A new speaker must hold this long before we switch (flicker guard).
    public var settleMs: Int64
    /// Re-emit the current speaker this often while they keep talking, so the
    /// downstream span (capped at 30 s) stays alive.
    public var refreshMs: Int64

    public init(settleMs: Int64 = 300, refreshMs: Int64 = 10_000) {
        self.settleMs = settleMs; self.refreshMs = refreshMs
    }

    /// Feed one poll; returns an event when the speaker changes (or refreshes).
    public mutating func update(_ obs: Observation, now: Int64) -> Event? {
        guard !obs.speaking.isEmpty else { candidate = nil; return nil }
        // Several marked at once: stay with the current speaker if still marked.
        if let cur = current, obs.speaking.contains(where: { $0.name == cur.name }) {
            candidate = nil
            if now - lastEmit >= refreshMs { lastEmit = now; return Event(t: now, person: cur) }
            return nil
        }
        let next = obs.speaking[0]
        if candidate?.name != next.name { candidate = next; candidateSince = now }
        guard now - candidateSince >= settleMs || current == nil else { return nil }
        current = next
        candidate = nil
        lastEmit = now
        // Report the moment they first showed as speaking.
        return Event(t: candidateSince, person: next)
    }
}
