import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI
import UniformTypeIdentifiers

/// Where the user writes: the text, what goes with it, and how the agent should work.
struct ComposerView: View {
    let session: ServerSession
    /// Missing for new work, which this message starts.
    let chat: Chat?
    @Environment(AppModel.self) private var model
    @State private var height: CGFloat = 20
    @State private var options = AgentOptions(models: [], commands: [])
    @State private var completion: Completion?
    /// What the user closed the list for. It opens again for another word.
    @State private var closed: Completion?
    @State private var files: [FoundFile] = []
    @State private var repositories: [Folder] = []
    @State private var highlighted = 0
    @State private var handle = MessageFieldHandle()
    @State private var isChoosingFiles = false
    @State private var isTargeted = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if !matches.isEmpty { list }
            if !draft.attachments.isEmpty { attachments }
            field
            controls
        }
        .padding(.init(top: 14, leading: 14, bottom: 10, trailing: 12))
        .background(Theme.card, in: .rect(cornerRadius: 12))
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .strokeBorder(isTargeted ? Theme.blue : Theme.strongLine)
        )
        .dropDestination(for: URL.self) { urls, _ in
            attach(urls)
        } isTargeted: {
            isTargeted = $0 && abilities?.attachments == true
        }
        .fileImporter(
            isPresented: $isChoosingFiles, allowedContentTypes: [.item],
            allowsMultipleSelection: true
        ) { result in
            if case .success(let urls) = result { _ = attach(urls) }
        }
        .task(id: "\(draftId)-\(agentId)-\(session.status == .online)") { await loadOptions() }
        .task(id: completion) { await findFiles() }
        .task(id: draftId) {
            guard chat == nil else { return }
            // The field needs a moment to get into its window.
            try? await Task.sleep(for: .milliseconds(50))
            handle.focus()
        }
        .onChange(of: completion) { highlighted = 0 }
    }

    private var field: some View {
        MessageField(
            text: Binding {
                draft.text
            } set: { text in
                model.changeDraft(in: draftId) { $0.text = text }
            }, height: $height, completion: $completion,
            returnStartsLine: model.preferences.returnStartsLine, handle: handle, onSend: send,
            onKey: take, onPaste: take
        )
        .frame(height: min(max(height, 20), 200))
        .overlay(alignment: .topLeading) {
            if draft.text.isEmpty {
                Text(prompt)
                    .font(.system(size: 14))
                    .foregroundStyle(Theme.muted)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            }
        }
    }

    private var prompt: String {
        let marks = [markedByAt, options.commands.isEmpty ? nil : "/ for commands"]
            .compactMap(\.self)
        return marks.isEmpty ? start : "\(start). Type \(marks.joined(separator: ", "))"
    }

    private var start: String {
        guard let chat else {
            if work.kind == .project, work.ticket != nil { return "Add something to the ticket, or just send" }
            return "Say what should be done"
        }
        return chat.projectId == nil
            ? "Give it some work" : "Ask about the \(ProjectWord.one), or give it new work"
    }

    private var markedByAt: String? {
        if offersRepositories { return "@ for repositories" }
        // The files of new work are not known yet.
        return chat == nil ? nil : "@ for files"
    }

    private var controls: some View {
        HStack(spacing: 10) {
            if abilities?.attachments == true {
                Button("Attach files", systemImage: "paperclip") { isChoosingFiles = true }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.plain)
                    .foregroundStyle(Theme.muted)
                    .help("Attach files. You can also paste them or drop them here.")
            }
            Group {
                if let chat {
                    AgentMenu(session: session, chat: chat)
                } else {
                    NewAgentMenu(session: session, agentId: agentId) { id in
                        // Each agent has its own models, so a choice does not go along.
                        options = AgentOptions(models: [], commands: [])
                        model.changeWork(on: session) {
                            $0.agentId = id
                            $0.settings = nil
                        }
                    }
                }
            }
            .font(.system(size: 13))
            ModelMenu(agentId: agentId, options: options, settings: settings) { save($0) }
            if abilities?.planFirst == true {
                Toggle(
                    "Plan first",
                    isOn: Binding {
                        settings.planFirst
                    } set: {
                        save(settings.with(planFirst: $0))
                    }
                )
                .toggleStyle(.checkbox)
                .font(.system(size: 12)).foregroundStyle(Theme.muted)
                .help("The agent shows a plan and waits for your yes before it changes anything")
            }
            if let context = chat?.context, context.sizeTokens > 0 {
                let share = Double(context.usedTokens) / Double(context.sizeTokens)
                Text("Memory \(Int((share * 100).rounded()))% full")
                    .font(.system(size: 12)).foregroundStyle(Theme.muted)
                    .help("How much of what the agent can keep in mind is used")
            }
            Spacer()
            if model.canStop {
                round("stop.fill", "Stop the agent", isPrimary: false) {
                    AppAction.stopAgent.run(in: model)
                }
            }
            round("arrow.up", "Send", isPrimary: true, action: send)
                .disabled(!canSend)
                .opacity(canSend ? 1 : 0.4)
        }
        .lineLimit(1)
    }

    private var agent: Agent? { session.agents.first { $0.id == agentId } }
    private var abilities: AgentAbilities? { agent?.abilities }
    private var draftId: String { chat?.id ?? model.newWorkId(on: session) }
    private var draft: Draft { model.drafts[draftId] ?? Draft() }
    /// Only counts without a chat.
    private var work: NewWork { model.work(on: session) }
    private var agentId: AgentId { chat?.agentId ?? model.agentId(for: work, on: session) }
    private var settings: ChatSettings {
        chat?.settings ?? work.settings ?? session.defaults(for: agentId)
    }

    /// The project that a mentioned repository is added to.
    private var project: Project? {
        chat.flatMap { chat in
            session.overview.project(of: chat).flatMap { $0.chatId == chat.id ? $0 : nil }
        }
    }

    private var offersRepositories: Bool {
        chat == nil ? work.kind == .project : project != nil
    }

    private var canSend: Bool {
        guard chat != nil else { return model.canStartWork(on: session) }
        if case .stopped = session.status { return false }
        return draft.canBeSent
    }

    private func send() {
        guard canSend else { return }
        guard let chat else {
            Task { await model.startWork(on: session) }
            return
        }
        if let project {
            let known = session.overview.repositories(of: project).map(\.folder)
            session.add(
                repositories: draft.mentionedRepositories.filter { !known.contains($0) },
                to: project.id
            ) { model.alert = $0 }
        }
        session.sendMessage(
            draft.message, attachments: draft.attachments.map(\.attachment), to: chat.id)
        model.drafts[draftId] = nil
    }

    private func save(_ settings: ChatSettings) {
        if let chat {
            model.perform(.editChatSettings(EditChatSettings(chatId: chat.id, settings: settings)))
        } else {
            model.changeWork(on: session) { $0.settings = settings }
        }
    }

    private func loadOptions() async {
        guard session.status == .online, !agentId.isEmpty,
            case .success(let found) = await session.findOptions(for: agentId, in: chat?.id),
            !Task.isCancelled
        else { return }
        options = found
    }

    private func round(
        _ symbol: String, _ label: String, isPrimary: Bool, action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 13, weight: .semibold))
                .foregroundStyle(isPrimary ? Theme.panel : Theme.text)
                .frame(width: 30, height: 30)
                .background(isPrimary ? Theme.text : Theme.bubble, in: .rect(cornerRadius: 8))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .help(label)
    }

    // MARK: Files and commands

    private struct Match: Identifiable {
        let id: String
        let symbol: String
        let title: String
        let detail: String
        let text: String
        /// Goes into the project when the message is sent.
        var repository: String?
    }

    private var matches: [Match] {
        guard let completion, completion != closed else { return [] }
        switch completion.kind {
        case .file:
            let folders = repositories.map { folder in
                Match(
                    id: folder.path,
                    symbol: folder.isRepository ? "arrow.triangle.branch" : "folder",
                    title: folder.name, detail: folder.parent, text: Completion.text(for: folder),
                    repository: folder.isRepository ? folder.path : nil)
            }
            return folders + files.map { file in
                Match(
                    id: file.path, symbol: file.isFolder ? "folder" : "doc", title: file.path,
                    detail: "", text: Completion.text(for: file))
            }
        case .command:
            return options.commands(matching: completion.query).map { command in
                Match(
                    id: command.name, symbol: "slash.circle",
                    title: ["/\(command.name)", command.argumentHint].compactMap(\.self)
                        .joined(separator: " "),
                    detail: command.description, text: "/\(command.name) ")
            }
        }
    }

    private var list: some View {
        let matches = matches
        return ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing: 1) {
                    ForEach(Array(matches.enumerated()), id: \.element.id) { index, match in
                        RowButton(isSelected: index == highlighted, action: { insert(match) }) {
                            Image(systemName: match.symbol)
                                .foregroundStyle(Theme.muted).frame(width: 16)
                            Text(match.title).lineLimit(1).truncationMode(.head).layoutPriority(1)
                            Text(match.detail).foregroundStyle(Theme.muted).lineLimit(1)
                            Spacer(minLength: 0)
                        }
                    }
                }
            }
            .frame(height: min(CGFloat(matches.count) * 32, 200))
            .onChange(of: highlighted) {
                if matches.indices.contains(highlighted) {
                    proxy.scrollTo(matches[highlighted].id)
                }
            }
        }
        .font(.system(size: 13))
        .padding(.bottom, 8)
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.line).frame(height: 1) }
    }

    private func take(_ key: MessageFieldKey) -> Bool {
        let matches = matches
        guard !matches.isEmpty else { return false }
        switch key {
        case .up: highlighted = max(highlighted - 1, 0)
        case .down: highlighted = min(highlighted + 1, matches.count - 1)
        case .choose:
            guard matches.indices.contains(highlighted) else { return false }
            insert(matches[highlighted])
        case .close: closed = completion
        }
        return true
    }

    private func insert(_ match: Match) {
        guard let completion else { return }
        if let repository = match.repository {
            model.changeDraft(in: draftId) { draft in
                if !draft.pickedRepositories.contains(repository) {
                    draft.pickedRepositories.append(repository)
                }
            }
        }
        handle.replace(completion.range, with: match.text)
        handle.focus()
    }

    private func findFiles() async {
        guard let completion, completion.kind == .file else {
            files = []
            repositories = []
            return
        }
        // Waits for a pause in the typing.
        try? await Task.sleep(for: .milliseconds(120))
        if Task.isCancelled { return }
        if offersRepositories {
            let found = await session.findFolders(completion.query, repositoriesOnly: true)
            if Task.isCancelled { return }
            repositories = (try? found.get()) ?? []
        } else {
            repositories = []
        }
        guard let chat else { return files = [] }
        let found = await session.findFiles(completion.query, in: chat.id)
        if !Task.isCancelled { files = found }
    }

    // MARK: Attachments

    private var attachments: some View {
        ScrollView(.horizontal) {
            HStack(spacing: 8) {
                ForEach(draft.attachments) { file in
                    AttachmentChip(attachment: file.attachment, state: file.state) {
                        model.changeDraft(in: draftId) { draft in
                            draft.attachments.removeAll { $0.id == file.id }
                        }
                    }
                }
            }
        }
        .scrollIndicators(.never)
    }

    /// Long text makes the message hard to read, so it goes along as a file.
    private static let longestPaste = 5000

    private func take(_ pasteboard: NSPasteboard) -> Bool {
        guard abilities?.attachments == true else { return false }
        let options: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
        if let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: options) as? [URL],
            !urls.isEmpty
        {
            return attach(urls)
        }
        if let text = pasteboard.string(forType: .string) {
            guard text.count > Self.longestPaste else { return false }
            attach(Data(text.utf8), name: "Pasted text.txt", type: .plainText)
            return true
        }
        guard let image = NSImage(pasteboard: pasteboard), let tiff = image.tiffRepresentation,
            let data = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:])
        else { return false }
        attach(data, name: "Pasted image.png", type: .png)
        return true
    }

    private func attach(_ urls: [URL]) -> Bool {
        guard abilities?.attachments == true else { return false }
        for url in urls {
            let isOpen = url.startAccessingSecurityScopedResource()
            defer { if isOpen { url.stopAccessingSecurityScopedResource() } }
            let values = try? url.resourceValues(forKeys: [.isRegularFileKey, .fileSizeKey])
            guard values?.isRegularFile == true else {
                model.alert = "“\(url.lastPathComponent)” is not a file. Type @ to point at a folder."
                continue
            }
            // Looks at the size first, because a huge file would fill the memory.
            guard let size = values?.fileSize, size <= ServerSession.largestAttachment else {
                model.alert = "“\(url.lastPathComponent)” is larger than 20 MB."
                continue
            }
            do {
                attach(
                    try Data(contentsOf: url), name: url.lastPathComponent,
                    type: UTType(filenameExtension: url.pathExtension) ?? .data)
            } catch {
                model.alert = "“\(url.lastPathComponent)” could not be read."
            }
        }
        return true
    }

    private func attach(_ data: Data, name: String, type: UTType) {
        guard data.count <= ServerSession.largestAttachment else {
            model.alert = "“\(name)” is larger than 20 MB."
            return
        }
        guard draft.attachments.count < Draft.mostAttachments else {
            model.alert = "One message can take \(Draft.mostAttachments) files."
            return
        }
        let file = DraftAttachment(
            name: name, mimeType: type.preferredMIMEType ?? "application/octet-stream", data: data)
        model.changeDraft(in: draftId) { $0.attachments.append(file) }
        Task {
            let failure = await session.upload(data, as: file.attachment)
            model.changeDraft(in: draftId) { draft in
                guard let index = draft.attachments.firstIndex(where: { $0.id == file.id })
                else { return }
                draft.attachments[index].state = failure.map { .failed($0) } ?? .ready
            }
        }
    }
}

/// Chooses the model, the effort and fast mode. Hidden when the agent offers no choice.
struct ModelMenu: View {
    let agentId: AgentId
    let options: AgentOptions
    let settings: ChatSettings
    let choose: (ChatSettings) -> Void

    var body: some View {
        if let summary = options.summary(of: settings) {
            Menu(summary) {
                Picker(
                    "Model",
                    selection: Binding {
                        options.model(for: settings)?.id
                    } set: { id in
                        choose(settings.with(options.models.first { $0.id == id }))
                    }
                ) {
                    ForEach(options.models, id: \.id) { Text($0.name).tag(Optional($0.id)) }
                }
                .pickerStyle(.inline)
                if let model = options.model(for: settings), !model.effortLevels.isEmpty {
                    Picker(
                        "Effort",
                        selection: Binding {
                            settings.effort ?? model.defaultEffort
                        } set: {
                            choose(settings.with(effort: $0))
                        }
                    ) {
                        ForEach(model.effortLevels, id: \.self) {
                            Text($0.capitalized).tag(Optional($0))
                        }
                    }
                    .pickerStyle(.inline)
                }
                if options.model(for: settings)?.supportsFast == true {
                    Section(fastCost) {
                        Toggle(
                            "Fast mode",
                            isOn: Binding {
                                settings.fast == true
                            } set: {
                                choose(settings.with(fast: $0))
                            })
                    }
                }
            }
            .menuStyle(.borderlessButton)
            .font(.system(size: 13))
            .fixedSize()
            .help("Model and effort, from the next message")
        }
    }

    /// Said next to the switch, because the user pays for it.
    private var fastCost: String {
        switch agentId {
        case "claude": "Billed separately, not from your plan"
        case "codex": "Uses up your plan sooner"
        default: "Costs more"
        }
    }
}
