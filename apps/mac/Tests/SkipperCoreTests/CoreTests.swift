#if canImport(CryptoKit)
    import CryptoKit
#else
    import Crypto
#endif
import Foundation
import SkipperProtocol
import Testing

@testable import SkipperCore

@Test func markdownIsSplitIntoBlocks() {
    let text = """
        # Title
        One
        two

        - a
          - b
        2. c
        > said
        ---
        ```swift
        let a = 1

        # not a title
        ```
        **bold** text
        """
    #expect(
        markdownBlocks(text) == [
            .heading(level: 1, "Title"),
            .paragraph("One\ntwo"),
            .listItem(marker: "•", depth: 0, "a"),
            .listItem(marker: "•", depth: 1, "b"),
            .listItem(marker: "2.", depth: 0, "c"),
            .quote("said"),
            .rule,
            .code(language: "swift", "let a = 1\n\n# not a title"),
            .paragraph("**bold** text"),
        ])
}

@Test func unfinishedMarkdownStillShows() {
    #expect(markdownBlocks("```\nhalf") == [.code(language: "", "half")])
    #expect(markdownBlocks("") == [])
    #expect(markdownBlocks("#hashtag 2.5 -x") == [.paragraph("#hashtag 2.5 -x")])
}

@Test func keysSignTheWayTheServerChecks() throws {
    for key in [DeviceKey.makeSoftware(), DeviceKey.make()] {
        let publicData = try #require(Data(base64Encoded: key.publicKey()))
        #expect(publicData.count == 65)
        let publicKey = try P256.Signing.PublicKey(x963Representation: publicData)
        let signature = try P256.Signing.ECDSASignature(
            derRepresentation: #require(Data(base64Encoded: key.sign("text"))))
        #expect(publicKey.isValidSignature(signature, for: Data("text".utf8)))
    }
}

@Test func savedServersArePrivate() throws {
    let folder = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
    defer { try? FileManager.default.removeItem(at: folder) }
    let url = folder.appending(path: "servers.json")
    let file = ServerFile(url: url)
    #expect(try file.load() == [])

    let server = SavedServer(
        name: "Example", address: "127.0.0.1:7420", fingerprint: "ab", deviceId: "device-1",
        key: .makeSoftware())
    try file.save([server])
    try file.save([server])
    #expect(try file.load() == [server])
    let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
    #expect(attributes[.posixPermissions] as? Int == 0o600)
    #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path) == ["servers.json"])
}

@Test func quietChatsReturnWhenTheyNeedAttention() {
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    func chat(_ status: ChatStatus, daysAgo: Double) -> Chat {
        let time = Timestamp(now - daysAgo * 86400)
        return Chat(
            id: "chat", projectId: nil, taskId: nil, title: "", agentId: "fake",
            nextAgentId: nil,
            settings: ChatSettings(model: nil, effort: nil, planFirst: false, fast: false), folder: "/", status: status, archived: false, context: nil, createdAt: time, updatedAt: time)
    }
    #expect(chat(.idle, daysAgo: 6).isActive(now: now))
    #expect(!chat(.idle, daysAgo: 8).isActive(now: now))
    #expect(chat(.needsYou, daysAgo: 8).isActive(now: now))
}

@Test func limitsShowHowMuchTimeHasPassed() {
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    let limit = AgentUsage.Limit(used: 1.2, resetsAt: now + 3600, period: 4 * 3600)
    #expect(limit.used == 1)
    #expect(limit.elapsed(at: now) == 0.75)
    #expect(limit.elapsed(at: now + 7200) == 1)
    #expect(AgentUsage.Limit(used: 0.5, resetsAt: nil, period: 60).elapsed(at: now) == nil)
    #expect(shortDuration(2 * 86400 + 3700) == "2d 1h")
    #expect(shortDuration(84 * 60) == "1h 24m")
    #expect(shortDuration(-5) == "0m")
}

@Test func theMeterShowsLimitsThatCoverEverything() {
    func limit(_ kind: PlanLimitKind, _ scope: String?, _ used: Double) -> PlanLimit {
        PlanLimit(
            kind: kind, scope: scope, usedPercent: used, resetsAt: 1_800_000_000_000,
            periodMinutes: 300)
    }
    let usage = AgentUsage(
        PlanLimits(
            agentId: "claude",
            limits: [limit(.weekly, "One model", 90), limit(.weekly, nil, 40)],
            usesPaidExtra: true, automaticWork: .allowed, readAt: 0), name: "Claude")
    #expect(usage.week?.used == 0.4)
    #expect(usage.week?.period == TimeInterval(18_000))
    #expect(usage.session == nil)
    #expect(usage.usesPaidExtra)
}

@Test func panelsShareTheSpace() throws {
    let children = [PanelNode.Child(.standard, weight: 3), PanelNode.Child(.standard)]
    #expect(PanelNode.sizes(of: children, in: 408, gap: 8) == [300, 100])
    let broken = [PanelNode.Child(.standard, weight: 0), PanelNode.Child(.standard, weight: .nan)]
    #expect(PanelNode.sizes(of: broken, in: 108, gap: 8) == [50, 50])

    let layout = PanelNode.split(.horizontal, children)
    let copy = try JSONDecoder().decode(PanelNode.self, from: JSONEncoder().encode(layout))
    #expect(copy == layout)
}

@Test func wordsWithAMarkCanBeCompleted() {
    func find(_ text: String) -> Completion? { Completion(in: text, at: text.endIndex) }
    #expect(find("Look at @src/or")?.query == "src/or")
    #expect(find("Look at @src/or")?.kind == .file)
    #expect(find("/rev")?.query == "rev")
    #expect(find("/rev")?.kind == .command)
    #expect(find("/usr/bin") == nil)
    #expect(find("Then /rev") == nil)
    #expect(find("me@example.com") == nil)
    #expect(find("@done ") == nil)
    #expect(find("") == nil)

    let text = "See @or now"
    let cursor = text.index(text.startIndex, offsetBy: 7)
    let completion = Completion(in: text, at: cursor)
    #expect(completion.map { String(text[$0.range]) } == "@or")
}

@Test func onlyRepositoriesThatTheTextStillNamesCount() {
    var draft = Draft()
    draft.pickedRepositories = ["/work/shop", "/work/shop-old", "/work/new"]
    draft.text = "Move it from @/work/shop-old to @/work/new."
    #expect(draft.mentionedRepositories == ["/work/shop-old", "/work/new"])
    draft.text += " See @/work/shop/README.md"
    #expect(draft.mentionedRepositories == ["/work/shop", "/work/shop-old", "/work/new"])

    var newer = Draft()
    newer.text = "And more"
    newer.putBack(draft)
    #expect(newer.text == draft.text + "\nAnd more")
    #expect(newer.mentionedRepositories == draft.mentionedRepositories)

    #expect(Completion.text(for: Folder(path: "/work/new", isRepository: true)) == "@/work/new ")
    #expect(Completion.text(for: Folder(path: "/work", isRepository: false)) == "@/work/")
}

@Test func tablesAreFoundInText() {
    let text = """
        Before
        | Name | Size |
        | :--- | ---: |
        | a \\| b | 1 |
        | short |
        After
        """
    #expect(
        markdownBlocks(text) == [
            .paragraph("Before"),
            .table(header: ["Name", "Size"], rows: [["a | b", "1"], ["short", ""]]),
            .paragraph("After"),
        ])
    #expect(markdownBlocks("a | b") == [.paragraph("a | b")])
    #expect(markdownBlocks("```\na | b\n--- | ---\n```") == [.code(language: "", "a | b\n--- | ---")])
}

@Test func anotherModelKeepsOnlyWhatItCanDo() {
    let large = Model(
        id: "large", name: "Large", description: nil, effortLevels: ["low", "high"],
        defaultEffort: "low", isDefault: true, supportsFast: true)
    let small = Model(
        id: "small", name: "Small", description: nil, effortLevels: [], defaultEffort: nil,
        isDefault: false, supportsFast: nil)
    let options = AgentOptions(models: [large, small], commands: [])
    let settings = ChatSettings(model: nil, effort: "high", planFirst: true, fast: true)
    #expect(options.summary(of: settings) == "Large, high, fast")
    #expect(settings.with(large).effort == "high")
    #expect(
        settings.with(small)
            == ChatSettings(model: "small", effort: nil, planFirst: true, fast: false))
    #expect(options.summary(of: settings.with(small)) == "Small")
}

@Test func addressesOfRepositoriesAreNotFolders() {
    for address in [
        "https://github.com/example/shop.git", "ssh://git@host/shop", "git@github.com:example/shop",
        "example/shop", " example/shop.js ",
    ] {
        #expect(isRepositoryAddress(address), "\(address)")
    }
    for other in ["", "shop", "/work/shop", "~/shop", "work/", "./shop", "a/b/c", "https://", "my shop/x"] {
        #expect(!isRepositoryAddress(other), "\(other)")
    }
}
