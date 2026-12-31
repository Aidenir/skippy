import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

struct TimelineRowView: View, Equatable {
    let row: TimelineRow

    var body: some View {
        switch row {
        case .userMessage(let item, let message): UserMessageView(item: item, message: message)
        case .agentMessage(_, let message):
            VStack(alignment: .leading, spacing: 10) {
                MarkdownView(text: message.text)
                BlocksView(blocks: message.attachments)
                if message.complete { CopyButton(text: message.text) }
            }
        case .activity(let items): ActivityView(items: items)
        case .subagent(let item, let subagent, let rows):
            Fold(
                title: subagent.title, symbol: "person.2", status: subagent.status, id: item.id
            ) {
                ForEach(rows) { TimelineRowView(row: $0) }
            }
        case .earlierSubagent(let id, let rows):
            Fold(title: "A subagent that started earlier", symbol: "person.2", id: id) {
                ForEach(rows) { TimelineRowView(row: $0) }
            }
        case .shell(_, let shell):
            Fold(title: shell.command, symbol: "terminal", status: shell.status) {
                CodeView(text: shell.output.isEmpty ? "No output yet" : shell.output)
            }
        case .notice(_, let notice): NoticeView(notice: notice)
        case .agentSwitch(_, let change): AgentSwitchNotice(change: change)
        case .handedOut(_, let work): HandedOutView(work: work)
        case .standingAnswer(_, let note): StandingAnswerNotice(note: note)
        case .answered(let request, let answer): AnsweredView(request: request, answer: answer)
        case .stopped(_, let end): StoppedView(end: end)
        }
    }
}

/// What the agent asked and what the user said.
private struct AnsweredView: View {
    let request: Request
    let answer: Answer

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(lines.indices, id: \.self) { index in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Image(systemName: "checkmark").font(.system(size: 11, weight: .semibold))
                    Text(lines[index].question)
                    Text(lines[index].answer).foregroundStyle(Theme.text)
                }
            }
        }
        .font(.system(size: 13))
        .foregroundStyle(Theme.muted)
        .textSelection(.enabled)
    }

    private var lines: [(question: String, answer: String)] {
        switch (request.content, answer) {
        case (.permission(let permission), .permission(let answer)):
            let option = permission.options.first { $0.id == answer.optionId }
            return [(permission.title, option?.label ?? "Answered")]
        case (.questions(let questions), .questions(let answer)):
            return questions.questions.map { question in
                let given = answer.answers.first { $0.questionId == question.id }
                let labels = question.options
                    .filter { given?.optionIds.contains($0.id) ?? false }.map(\.label)
                let parts = labels + [given?.text].compactMap(\.self)
                return (question.text, parts.joined(separator: ", "))
            }
        case (.plan, .plan(let answer)):
            let note = answer.note.map { " “\($0)”" } ?? ""
            return [("The plan", (answer.approved ? "Go ahead." : "Change it.") + note)]
        default: return []
        }
    }
}

private struct UserMessageView: View {
    let item: Item
    let message: UserMessage
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .trailing, spacing: 6) {
            if message.sender == .skipper {
                Text(message.passedOnText == nil ? "From Skipper" : "From the \(ProjectWord.one)’s chat")
                    .font(.system(size: 12)).foregroundStyle(Theme.muted)
            }
            AttachmentsView(attachments: message.attachments)
            let text = message.passedOnText ?? message.text
            if !text.isEmpty { Bubble(text: text) }
            if message.delivery == .waiting {
                HStack(spacing: 10) {
                    Text("Waiting for the agent to finish").foregroundStyle(Theme.muted)
                    if canChange {
                        Button("Edit") { model.sheet = .editMessage(item, message) }
                        Button("Remove") {
                            model.perform(.removeMessage(RemoveMessage(itemId: item.id)))
                        }
                    }
                }
                .buttonStyle(.link)
                .font(.system(size: 12))
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }

    private var canChange: Bool {
        guard message.sender == .user, let session = model.session,
            let chat = session.overview.chats[item.chatId]
        else { return false }
        return session.agents.first { $0.id == chat.agentId }?.abilities.editWaiting ?? false
    }
}

/// A task that the agent created or passed something on to, with how it is going now.
private struct HandedOutView: View {
    let work: HandedOut
    @Environment(AppModel.self) private var model

    var body: some View {
        let label = work.kind == .created ? "Created a task" : "Passed on to a task"
        if let session = model.session, let task = session.overview.tasks[work.taskId] {
            Button { model.open(task) } label: {
                HStack(spacing: 8) {
                    StatusIcon(mark: StatusMark(task.status)).frame(width: 16)
                    Text(label).foregroundStyle(Theme.muted)
                    Text(task.title).fontWeight(.medium).lineLimit(1)
                    Text(session.overview.activity(of: task) ?? StatusMark(task.status).label)
                        .foregroundStyle(Theme.muted).lineLimit(1)
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .foregroundStyle(Theme.muted)
                }
                .font(.system(size: 13))
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .help(work.text ?? "Open “\(task.title)”")
        } else {
            Label(label, systemImage: "checklist")
                .font(.system(size: 13)).foregroundStyle(Theme.muted)
        }
    }
}

private struct StoppedView: View {
    let end: TurnEnd

    var body: some View {
        Text([reason, end.message].compactMap(\.self).joined(separator: " "))
            .font(.system(size: 13))
            .foregroundStyle(Theme.muted)
            .textSelection(.enabled)
    }

    private var reason: String? {
        switch end.reason {
        case .finished: nil
        case .interrupted: "You stopped the agent."
        case .maxTokens: "The agent stopped because its answer became too long."
        case .maxRequests: "The agent stopped because it took too many steps."
        case .refused: "The agent declined to go on."
        case .failed: "The agent ran into an error."
        case .agentLost: "The agent quit unexpectedly."
        }
    }
}

struct Bubble: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 14))
            .lineSpacing(3)
            .textSelection(.enabled)
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(
                Theme.bubble,
                in: .rect(
                    topLeadingRadius: 14, bottomLeadingRadius: 14, bottomTrailingRadius: 4,
                    topTrailingRadius: 14)
            )
            .frame(maxWidth: 520, alignment: .trailing)
    }
}

private struct NoticeView: View {
    let notice: Notice

    var body: some View {
        Label(notice.text, systemImage: symbol)
            .font(.system(size: 13))
            .foregroundStyle(notice.level == .error ? Theme.red : Theme.muted)
            .textSelection(.enabled)
    }

    private var symbol: String {
        switch notice.level {
        case .info: "info.circle"
        case .warning: "exclamationmark.triangle"
        case .error: "xmark.octagon"
        }
    }
}

/// A line that opens to show more. Closed at first.
struct Fold<Content: View>: View {
    let title: String
    let symbol: String
    var status: WorkStatus?
    /// Lets it be opened from outside, through `openFolds`.
    var id: ItemId?
    @ViewBuilder let content: Content
    @State private var isOpen = false
    @Environment(\.openFolds) private var openFolds

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Button {
                isOpen.toggle()
            } label: {
                HStack(spacing: 8) {
                    icon.frame(width: 16)
                    Text(title).lineLimit(1).truncationMode(.middle)
                    if status == .failed { Text("failed").foregroundStyle(Theme.red) }
                    if status == .stopped { Text("stopped") }
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .rotationEffect(.degrees(isOpen ? 90 : 0))
                }
                .font(.system(size: 13))
                .foregroundStyle(Theme.muted)
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityValue(isOpen ? "Open" : "Closed")
            if isOpen {
                VStack(alignment: .leading, spacing: 10) { content }
                    .padding(.leading, 14)
                    .overlay(alignment: .leading) {
                        Rectangle().fill(Theme.line).frame(width: 1)
                    }
                    .padding(.leading, 8)
            }
        }
        .onChange(of: id.map { openFolds.contains($0) } ?? false, initial: true) { _, isWanted in
            if isWanted { isOpen = true }
        }
    }

    @ViewBuilder private var icon: some View {
        if status == .running {
            Spinner(color: Theme.yellow).frame(width: 13, height: 13)
        } else {
            Image(systemName: symbol)
        }
    }
}

/// Tool calls and thoughts as one line, so that code stays out of sight until asked for.
private struct ActivityView: View {
    let items: [Item]

    var body: some View {
        Fold(title: summary(of: items), symbol: "wrench.and.screwdriver", status: status) {
            ForEach(items, id: \.id) { item in
                switch item.content {
                case .toolCall(let call): ToolCallView(call: call)
                case .thought(let thought):
                    MarkdownView(text: thought.text).foregroundStyle(Theme.muted)
                case .other(let other): BlocksView(blocks: [.other(other)])
                default: EmptyView()
                }
            }
        }
    }

    private var status: WorkStatus? {
        let isRunning = items.contains {
            if case .toolCall(let call) = $0.content { call.status == .running } else { false }
        }
        return isRunning ? .running : nil
    }
}

private struct ToolCallView: View {
    let call: ToolCall

    var body: some View {
        if call.content.isEmpty {
            Label(call.title, systemImage: symbol)
                .font(.system(size: 13))
                .foregroundStyle(call.status == .failed ? Theme.red : Theme.muted)
        } else {
            Fold(title: call.title, symbol: symbol, status: call.status == .failed ? .failed : nil)
            {
                BlocksView(blocks: call.content)
            }
        }
    }

    private var symbol: String {
        switch call.kind {
        case .read: "doc.text"
        case .edit: "pencil"
        case .delete: "trash"
        case .move: "folder"
        case .search: "magnifyingglass"
        case .execute: "terminal"
        case .think: "brain"
        case .fetch: "globe"
        case .switchMode, .other: "wrench.and.screwdriver"
        }
    }
}

/// Extra content from an agent or a tool.
struct BlocksView: View {
    let blocks: [Block]
    @Environment(AppModel.self) private var model

    var body: some View {
        ForEach(blocks.indices, id: \.self) { index in
            switch blocks[index] {
            case .text(let text): CodeView(text: text.text)
            case .image(let image): picture(image)
            case .link(let link): LinkView(link: link)
            case .diff(let diff):
                Fold(title: diff.path, symbol: "plus.forwardslash.minus") {
                    if let old = diff.oldText {
                        Text("Before").font(.system(size: 12)).foregroundStyle(Theme.muted)
                        CodeView(text: old)
                        Text("After").font(.system(size: 12)).foregroundStyle(Theme.muted)
                    }
                    CodeView(text: diff.newText)
                    Button("Open this file") { model.openFile(named: diff.path) }
                        .buttonStyle(SecondaryButton())
                }
            case .other(let other):
                Fold(title: other.kind, symbol: "curlybraces") { CodeView(text: other.json) }
            }
        }
    }

    @ViewBuilder private func picture(_ block: ImageBlock) -> some View {
        if let data = Data(base64Encoded: block.data), let image = NSImage(data: data) {
            Image(nsImage: image)
                .resizable()
                .scaledToFit()
                .frame(maxWidth: min(image.size.width, 520), maxHeight: 400, alignment: .leading)
                .clipShape(.rect(cornerRadius: 8))
        } else {
            Text("An image that cannot be shown").foregroundStyle(Theme.muted)
        }
    }
}

/// Only web links open. An agent could otherwise get the user to open any file or app.
private struct LinkView: View {
    let link: LinkBlock

    var body: some View {
        if let url = URL(string: link.uri), isWebLink(url) {
            Link(link.name, destination: url).help(link.uri)
        } else {
            Label(link.name, systemImage: "doc").foregroundStyle(Theme.muted).help(link.uri)
        }
    }
}

func isWebLink(_ url: URL) -> Bool {
    ["http", "https"].contains(url.scheme?.lowercased())
}

struct CodeView: View {
    let text: String
    /// More than this makes the window slow, and nobody reads it here.
    private static let limit = 20_000
    @State private var isHovered = false

    var body: some View {
        ScrollView(.horizontal) {
            Text(text.count > Self.limit ? "…" + text.suffix(Self.limit) : text)
                .font(.system(size: 12, design: .monospaced))
                .textSelection(.enabled)
                .fixedSize()
                .padding(10)
        }
        .scrollIndicators(.automatic)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.backdrop, in: .rect(cornerRadius: 8))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.line))
        .overlay(alignment: .topTrailing) {
            if isHovered {
                CopyButton(text: text)
                    .labelStyle(.iconOnly)
                    .padding(8)
                    .background(Theme.card, in: .rect(cornerRadius: 6))
                    .padding(4)
            }
        }
        .onHover { isHovered = $0 }
    }
}

private struct OpenFoldsKey: EnvironmentKey {
    static let defaultValue: Set<ItemId> = []
}

extension EnvironmentValues {
    /// The folds around a message that is about to be shown. `@Entry` would be shorter, but it
    /// only builds with all of Xcode, and people install Skipper with the command line tools.
    var openFolds: Set<ItemId> {
        get { self[OpenFoldsKey.self] }
        set { self[OpenFoldsKey.self] = newValue }
    }
}
