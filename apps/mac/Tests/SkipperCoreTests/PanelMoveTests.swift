import Foundation
import Testing

@testable import SkipperCore

@Suite struct PanelMoveTests {
    private let one = PanelContent.terminal("one")
    private let two = PanelContent.terminal("two")
    private let file = PanelContent.file("a.ts")

    /// The chat above two terminals, with a file on the right.
    private var layout: PanelNode {
        PanelNode.standard.adding(terminal: "one").adding(terminal: "two").adding(file: file)
    }

    private func tabs(_ node: PanelNode) -> [[PanelContent]] { node.panels.map(\.tabs) }

    @Test func tabsMoveWithinAndBetweenPanels() {
        #expect(tabs(layout) == [[.chat], [one, two], [file]])
        let swapped = layout.moving(one, to: .tabs(of: two, at: 2))
        #expect(tabs(swapped) == [[.chat], [two, one], [file]])
        #expect(swapped.front == [.chat, one, file])
        #expect(layout.moving(one, to: .tabs(of: one, at: 0)).front == [.chat, one, file])

        let joined = layout.moving(two, to: .tabs(of: file, at: 0))
        #expect(tabs(joined) == [[.chat], [one], [two, file]])
        #expect(joined.front == [.chat, one, two])
        // A panel goes when its last tab does.
        #expect(tabs(layout.moving(file, to: .tabs(of: .chat, at: 9))) == [[.chat, file], [one, two]])
    }

    @Test func aTabMakesItsOwnPanelAtAnEdge() {
        let split = layout.moving(two, to: .side(.left, of: one))
        #expect(tabs(split) == [[.chat], [two], [one], [file]])
        #expect(tabs(layout.moving(two, to: .side(.down, of: two))) == [[.chat], [one], [two], [file]])
        #expect(layout.moving(file, to: .side(.left, of: file)) == layout)
        #expect(tabs(layout.moving(file, to: .side(.up, of: .chat))) == [[file], [.chat], [one, two]])
        #expect(layout.moving(.files, to: .side(.up, of: .chat)) == layout)
    }

    @Test func theKeyboardMovesOneStepAtATime() throws {
        #expect(layout.neighbor(of: one, on: .up)?.tabs == [.chat])
        // The chat is taller than the terminals, so it is the neighbor.
        #expect(layout.neighbor(of: file, on: .left)?.tabs == [.chat])
        #expect(layout.neighbor(of: file, on: .right) == nil)

        let right = try #require(layout.moving(two, toward: .right))
        #expect(tabs(right) == [[.chat], [one], [file, two]])
        let down = try #require(right.moving(two, toward: .down))
        #expect(tabs(down) == [[.chat], [one], [file], [two]])
        #expect(down.neighbor(of: two, on: .up)?.tabs == [file])

        #expect(PanelNode.standard.moving(.chat, toward: .left) == nil)
        #expect(layout.moving(file, toward: .right) == nil)
        let below = try #require(layout.moving(file, toward: .down))
        #expect(tabs(below) == [[.chat], [one, two], [file]])
        #expect(below.moving(file, toward: .down) == nil)
    }

    @Test func edgesOfAPanelMakeANewOne() {
        func target(_ x: Double, _ y: Double) -> PanelNode.Target? { layout.drop(x: x, y: y)?.target }
        #expect(target(0.25, 0.33) == .tabs(of: .chat, at: 1))
        #expect(target(0.02, 0.33) == .side(.left, of: .chat))
        #expect(target(0.25, 0.65) == .side(.down, of: .chat))
        #expect(target(0.25, 0.83) == .tabs(of: two, at: 2))
        #expect(target(0.99, 0.5) == .side(.right, of: file))
        #expect(target(1.2, 0.5) == nil)
        let area = layout.drop(x: 0.99, y: 0.5)?.area
        #expect(area?.x == 0.75)
        #expect(area?.width == 0.25)
        #expect(area?.height == 1)
    }

    @Test func panelsAreResizedButNeverVanish() throws {
        func widths(_ node: PanelNode) -> [Double] { node.panels.map { ($0.width * 100).rounded() } }
        func heights(_ node: PanelNode) -> [Double] { node.panels.map { ($0.height * 100).rounded() } }
        #expect(widths(layout) == [50, 50, 50])
        #expect(widths(layout.resizing(at: [], after: 0, by: 0.2)) == [70, 70, 30])
        #expect(widths(layout.resizing(at: [], after: 0, by: 5)) == [88, 88, 12])
        #expect(heights(layout) == [67, 33, 100])
        #expect(heights(layout.resizing(at: [0], after: 0, by: -0.1667)) == [50, 50, 100])
        for (path, index) in [([], 1), ([], -1), ([7], 0), ([1], 0)] {
            #expect(layout.resizing(at: path, after: index, by: 0.1) == layout)
        }
        #expect(layout.resizing(at: [], after: 0, by: .nan) == layout)

        #expect(widths(layout.growing(file, along: .horizontal, by: 0.1)) == [40, 40, 60])
        #expect(widths(layout.growing(one, along: .horizontal, by: 0.1)) == [60, 60, 40])
        #expect(heights(layout.growing(one, along: .vertical, by: 0.1)) == [57, 43, 100])
        #expect(layout.growing(file, along: .vertical, by: 0.1) == layout)
    }

    @Test func aSavedLayoutComesBackAndADamagedOneDoesNot() throws {
        let data = try JSONEncoder().encode(layout)
        let restored = PanelNode.restored(from: data)
        #expect(tabs(restored) == tabs(layout))
        #expect(restored.front == layout.front)
        #expect(PanelNode.restored(from: data.dropLast(3)) == .standard)

        func saved(_ node: PanelNode) throws -> PanelNode {
            PanelNode.restored(from: try JSONEncoder().encode(node))
        }
        #expect(try saved(.tabs([one], selected: 0)) == .standard)
        #expect(try saved(.tabs([.chat, .chat], selected: 0)) == .standard)
        #expect(try saved(.tabs([.chat, one], selected: 9)) == .tabs([.chat, one], selected: 1))
        #expect(try saved(.split(.vertical, [])) == .standard)
        let nested = PanelNode.split(
            .vertical, [.init(.split(.vertical, [.init(.standard)])), .init(.tabs([], selected: 0))])
        #expect(try saved(nested) == .standard)
    }

    /// Whatever is moved where, nothing is lost and nothing shows up twice.
    @Test func noMoveLosesAPanel() {
        let all = Set(layout.contents)
        var seen: [PanelNode] = [layout]
        for _ in 0..<2 {
            for node in seen {
                for content in all {
                    for anchor in all {
                        var targets = PanelNode.Side.allCases.map { PanelNode.Target.side($0, of: anchor) }
                        targets += (0...3).map { .tabs(of: anchor, at: $0) }
                        for target in targets {
                            let moved = node.moving(content, to: target)
                            #expect(moved.contents.count == all.count && Set(moved.contents) == all)
                            #expect(moved.hasSamePlaces(as: moved.tidy))
                            if !seen.contains(moved), seen.count < 60 { seen.append(moved) }
                        }
                    }
                }
            }
        }
    }
}
