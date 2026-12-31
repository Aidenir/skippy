import SkipperCore
import Testing

@testable import Skipper

/// The entries of every action and settings page, also those that are not possible now.
@MainActor private var entries: [PaletteEntry] {
    let model = AppModel()
    return AppAction.allCases.map { $0.entry(in: model) } + SettingsPage.allCases.map(\.entry)
}

@MainActor private func search(_ text: String) -> [PaletteEntry.Target] {
    let palette = Palette(commands: entries, session: nil, project: nil)
    palette.text = text
    return palette.hits.map(\.id)
}

@Test @MainActor func everyActionAndSettingIsFound() {
    for entry in entries {
        #expect(search(entry.title).first == entry.id, "\(entry.title)")
        // With its last letter missing, and with two letters swapped.
        var letters = Array(entry.title.filter { $0 != "…" })
        #expect(search(String(letters.dropLast())).contains(entry.id), "\(entry.title)")
        letters.swapAt(1, 2)
        #expect(search(String(letters)).contains(entry.id), "\(String(letters))")
        for word in entry.keywords {
            #expect(search(word).contains(entry.id), "\(word) for \(entry.title)")
        }
    }
}

@Test @MainActor func projectsAreFoundByTheirUsualName() {
    #expect(search("new project").first == .action(AppAction.newProject.rawValue))
    #expect(search("all projects").first == .action(AppAction.showAllProjects.rawValue))
    #expect(search("new \(ProjectWord.one)").first == .action(AppAction.newProject.rawValue))
}
