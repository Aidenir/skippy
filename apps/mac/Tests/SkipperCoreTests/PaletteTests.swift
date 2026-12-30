import Foundation
import SkipperProtocol
import Testing

@testable import SkipperCore

/// Titles like those of the app's actions, and names a user could give.
private let titles = [
    "New Project…", "New Chat…", "New Task…", "Rename Project…", "Pin Project",
    "Archive Project…", "Stop Agent…", "New Terminal", "Show Files", "Save File", "Next Tab",
    "Next Panel", "Move Tab Left", "Move Tab Right", "Make Panel Wider", "Close Tab",
    "Reopen Closed Tab", "Put Panels Back in Order", "Show Needs You", "Show All Tasks",
    "Show All Projects", "Show All Chats", "Hide Sidebar", "Hide Chat Details",
    "Linear and GitHub…", "Add Server…", "Next Server", "Open Example Server", "Remove Server…",
    "Check for Updates…", "Gift cards in the checkout", "Merge #12 Show the balance…",
    "Räksmörgås på menyn", "Fix the login page",
]

private func search(_ text: String, in titles: [String] = titles) -> [PaletteHit] {
    let entries = titles.map { PaletteEntry(.action($0), title: $0) }
    return PaletteIndex(entries).search(text)
}

/// What was searched for is between brackets.
private func show(_ pieces: [SearchText]) -> String {
    pieces.map { $0.matches ? "[\($0.text)]" : $0.text }.joined()
}

@Test(arguments: [
    // Swapped, missing, extra and wrong letters.
    ("nwe project", "New Project…"), ("new projetc", "New Project…"),
    ("new prject", "New Project…"), ("nw chat", "New Chat…"), ("new chta", "New Chat…"),
    ("archvie", "Archive Project…"), ("arhcive", "Archive Project…"),
    ("trminal", "New Terminal"), ("termnial", "New Terminal"), ("teminal", "New Terminal"),
    ("reneme", "Rename Project…"), ("sotp agent", "Stop Agent…"), ("stop agnet", "Stop Agent…"),
    ("sidbar", "Hide Sidebar"), ("sidebra", "Hide Sidebar"), ("updtaes", "Check for Updates…"),
    ("upadtes", "Check for Updates…"), ("githbu", "Linear and GitHub…"),
    ("lienar", "Linear and GitHub…"), ("exmaple", "Open Example Server"),
    ("remvoe server", "Remove Server…"), ("mrege", "Merge #12 Show the balance…"),
    ("gfit cards", "Gift cards in the checkout"), ("chekout", "Gift cards in the checkout"),
    ("loign", "Fix the login page"), ("balence", "Merge #12 Show the balance…"),
    // Letters left out on purpose, joined words and first letters.
    ("prjct nw", "New Project…"), ("trmnl", "New Terminal"), ("newchat", "New Chat…"),
    ("savefile", "Save File"), ("np", "New Project…"), ("sny", "Show Needs You"),
    ("cfu", "Check for Updates…"),
    // Unfinished words, in any order, without accents.
    ("log fix", "Fix the login page"), ("term", "New Terminal"), ("wid", "Make Panel Wider"),
    ("raksmorgas", "Räksmörgås på menyn"), ("RÄKSM", "Räksmörgås på menyn"),
    ("12", "Merge #12 Show the balance…"), ("tab left", "Move Tab Left"),
])
func aMisspelledSearchFindsWhatWasMeant(_ text: String, _ title: String) {
    let found = search(text).map(\.entry.title)
    #expect(found.first == title, "\(text) gave \(found.prefix(4))")
}

@Test func everyTitleIsFoundByItsOwnWords() {
    for title in titles {
        #expect(search(title).first?.entry.title == title)
        let backwards = title.split(separator: " ").reversed().joined(separator: " ")
        #expect(search(backwards).first?.entry.title == title, "\(backwards)")
    }
}

@Test func whatFitsNothingFindsNothing() {
    for text in ["", " ", "…", "elephant", "new elephant", "xq", "projects are never this long"] {
        #expect(search(text) == [], "\(text)")
    }
}

@Test func lookalikesStayAwayFromGoodMatches() {
    let found = search("task", in: ["New Task", "Tusks", "Task list", "Mask"])
    #expect(found.map(\.entry.title) == ["Task list", "New Task"])
    #expect(search("tsak", in: ["New Task"]).map { show($0.title) } == ["New [Task]"])
    #expect(search("logpag", in: ["The log page"]).map { show($0.title) } == ["The [log] [pag]e"])
    #expect(search("prjct", in: ["👩‍👩‍👧 Project"]).map { show($0.title) } == ["👩‍👩‍👧 [Pr]o[j]e[ct]"])
}

@Test func keywordsAndAgeDecideBetweenEntries() {
    let entries = [
        PaletteEntry(.task("a"), title: "Gift cards", keywords: ["SHOP-41"], updatedAt: 1),
        PaletteEntry(.task("b"), title: "Gift cards", keywords: ["SHOP-42"], updatedAt: 3),
        PaletteEntry(
            .task("c"), title: "Gift cards", keywords: ["SHOP-43"], isArchived: true, updatedAt: 9),
    ]
    let search = { (text: String) in PaletteIndex(entries).search(text).map(\.id) }
    #expect(search("shop-41").first == .task("a"))
    #expect(search("shop 42 gift").first == .task("b"))
    #expect(search("gift") == [.task("b"), .task("a"), .task("c")])
}

@Test func aBigServerIsSearchedInAnInstant() {
    let words = ["fix", "the", "login", "page", "checkout", "balance", "archive", "terminal"]
    let entries = (0..<5000).map { number in
        PaletteEntry(
            .task("\(number)"),
            title: (0..<6).map { words[(number / ($0 + 1) + $0) % words.count] }
                .joined(separator: " "))
    }
    let index = PaletteIndex(entries)
    // The fastest of a few, because other tests run at the same time.
    let time = (0..<3).map { _ in
        ContinuousClock().measure { _ = index.search("chekout blance") }
    }.min()!
    print("Searching 5000 entries took \(time)")
    // Builds for tests are many times slower than those for users.
    #expect(time < .seconds(2))
}
