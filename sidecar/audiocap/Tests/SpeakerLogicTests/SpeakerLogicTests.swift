import XCTest
@testable import SpeakerLogic

// Fixture trees are hand-written approximations of the Zoom / Teams windows,
// NOT captured from real calls. Replace them with real `--dump-ax` output.
final class SpeakerLogicTests: XCTestCase {
    func zoomTree(talking: String?) -> AXNode {
        AXNode(role: "AXWindow", title: "Zoom Meeting", children: [
            AXNode(role: "AXGroup", children: [
                AXNode(role: "AXButton", desc: "Mute"),
                AXNode(role: "AXButton", desc: "Participants"),
            ]),
            AXNode(role: "AXStaticText", value: talking.map { "Talking: \($0)" } ?? ""),
            AXNode(role: "AXTable", children: [
                AXNode(role: "AXRow", desc: "Khush Mutha (Host, me), Unmuted"),
                AXNode(role: "AXRow", desc: "Ana Shah, Muted"),
                AXNode(role: "AXRow", desc: "Rahul Verma, Unmuted, Video on"),
            ]),
        ])
    }

    func testZoomTalkingLabelAndRoster() {
        let o = SpeakerParser.analyze(zoomTree(talking: "Rahul Verma"), app: .zoom)
        XCTAssertEqual(o.speaking, [Person(name: "Rahul Verma", isSelf: false)])
        XCTAssertEqual(Set(o.participants.map(\.name)), ["Rahul Verma", "Khush Mutha", "Ana Shah"])
        XCTAssertTrue(o.participants.first { $0.name == "Khush Mutha" }!.isSelf)
        XCTAssertFalse(o.participants.contains { $0.name == "Mute" || $0.name == "Participants" })
    }

    func testZoomNobodyTalking() {
        XCTAssertTrue(SpeakerParser.analyze(zoomTree(talking: nil), app: .zoom).speaking.isEmpty)
    }

    func testTeamsSpeakingTile() {
        let tree = AXNode(role: "AXWindow", title: "Meeting with Ana | Microsoft Teams", children: [
            AXNode(role: "AXGroup", desc: "Ana Shah, Speaking, Video on"),
            AXNode(role: "AXGroup", desc: "Khush Mutha (You), Muted"),
            AXNode(role: "AXGroup", desc: "Leave"),
        ])
        let o = SpeakerParser.analyze(tree, app: .teams)
        XCTAssertEqual(o.speaking.map(\.name), ["Ana Shah"])
        XCTAssertEqual(Set(o.participants.map(\.name)), ["Ana Shah", "Khush Mutha"])
        XCTAssertTrue(o.participants.first { $0.name == "Khush Mutha" }!.isSelf)
    }

    func testIsSpeakingPhrase() {
        let tree = AXNode(role: "AXStaticText", value: "Rahul Verma is speaking")
        XCTAssertEqual(SpeakerParser.analyze(tree, app: .teams).speaking.map(\.name), ["Rahul Verma"])
    }

    func testCleanNameRejectsUI() {
        XCTAssertNil(SpeakerParser.cleanName("Share Screen"))
        XCTAssertNil(SpeakerParser.cleanName("12:30"))
        XCTAssertNil(SpeakerParser.cleanName("https://zoom.us/j/1"))
        XCTAssertEqual(SpeakerParser.cleanName("Ana (me)")?.isSelf, true)
    }

    func testTrackerSettlesAndRefreshes() {
        var t = SpeakerTracker(settleMs: 300, refreshMs: 10_000)
        let ana = Person(name: "Ana", isSelf: false), raj = Person(name: "Raj", isSelf: false)
        XCTAssertEqual(t.update(Observation(speaking: [ana]), now: 0)?.person, ana)
        XCTAssertNil(t.update(Observation(speaking: [ana]), now: 400))
        // Raj flickers for one poll: no switch.
        XCTAssertNil(t.update(Observation(speaking: [raj]), now: 800))
        XCTAssertNil(t.update(Observation(speaking: []), now: 1200))
        XCTAssertNil(t.update(Observation(speaking: [raj]), now: 1600))
        let e = t.update(Observation(speaking: [raj]), now: 2000)
        XCTAssertEqual(e?.person, raj)
        XCTAssertEqual(e?.t, 1600)
        // Both marked: keep Raj; refresh after 10 s.
        XCTAssertNil(t.update(Observation(speaking: [ana, raj]), now: 5000))
        XCTAssertEqual(t.update(Observation(speaking: [raj]), now: 12_100)?.person, raj)
    }
}
