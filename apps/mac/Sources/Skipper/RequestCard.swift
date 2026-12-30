import SkipperProtocol
import SwiftUI

/// Something an agent asks, with the answers as buttons.
struct RequestCard: View {
    let request: Request
    var showsChat = false
    @Environment(AppModel.self) private var model
    @State private var isAnswering = false

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if showsChat, let chat = model.session?.overview.chats[request.chatId] {
                Button(model.session?.overview.name(of: chat) ?? chat.name) { model.destination = .chat(chat.id) }
                    .buttonStyle(.link)
                    .font(.system(size: 12))
            }
            switch request.content {
            case .permission(let permission):
                PermissionView(permission: permission) { send(.permission($0)) }
            case .questions(let questions):
                QuestionsView(questions: questions.questions) {
                    send(.questions(QuestionsAnswer(answers: $0)))
                }
            case .plan(let plan):
                PlanView(plan: plan) { approved, words in
                    // An agent only reads a note with a no. With a yes it goes as a message.
                    send(
                        .plan(PlanAnswer(approved: approved, note: approved ? nil : words)),
                        then: approved ? words : nil)
                }
            }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.card, in: .rect(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.line))
        .disabled(isAnswering)
    }

    private func send(_ answer: Answer, then message: String? = nil) {
        guard let session = model.session else { return }
        isAnswering = true
        Task {
            let command = Command.answerRequest(
                AnswerRequest(requestId: request.id, answer: answer))
            if case .failed(let failure) = await session.perform(command) {
                model.alert = failure.message
                isAnswering = false
            } else if let message {
                session.sendMessage(message, to: request.chatId)
            }
        }
    }
}

struct RequestTitle: View {
    let text: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            StatusIcon(mark: .needsYou, size: 16)
                .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 3 }
            Text(text).font(.system(size: 14, weight: .semibold)).textSelection(.enabled)
        }
    }
}

private struct PermissionView: View {
    let permission: Permission
    let answer: (PermissionAnswer) -> Void

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) {
                RequestTitle(text: permission.title).fixedSize()
                Spacer(minLength: 0)
                buttons
            }
            VStack(alignment: .leading, spacing: 10) {
                RequestTitle(text: permission.title)
                FlowLayout { buttons }
            }
        }
    }

    @ViewBuilder private var buttons: some View {
        // Only a single yes stands out. A lasting one should be a deliberate choice.
        let main = permission.options.first { $0.kind == .allowOnce }?.id
        ForEach(permission.options, id: \.id) { option in
            let button = Button(option.label) {
                answer(PermissionAnswer(optionId: option.id, note: nil))
            }
            if option.id == main {
                button.buttonStyle(PrimaryButton())
            } else {
                button.buttonStyle(SecondaryButton())
            }
        }
    }
}

private struct QuestionsView: View {
    let questions: [Question]
    let answer: ([QuestionAnswer]) -> Void
    @State private var chosen: [String: Set<String>] = [:]
    @State private var texts: [String: String] = [:]

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            ForEach(questions, id: \.id) { question in
                VStack(alignment: .leading, spacing: 8) {
                    RequestTitle(text: question.text)
                    ForEach(question.options, id: \.id) { option($0, of: question) }
                    if question.allowsText {
                        TextField("Or answer in your own words", text: text(for: question))
                            .textFieldStyle(.plain)
                            .font(.system(size: 13))
                            .padding(.horizontal, 10)
                            .frame(height: 32)
                            .overlay(
                                RoundedRectangle(cornerRadius: 7).strokeBorder(Theme.strongLine)
                            )
                            .onSubmit(send)
                    }
                }
            }
            Button("Answer", action: send)
                .buttonStyle(PrimaryButton())
                .disabled(!isComplete)
        }
    }

    private func option(_ option: QuestionOption, of question: Question) -> some View {
        let isChosen = chosen[question.id]?.contains(option.id) ?? false
        let shape = question.allowsSeveral ? "square" : "circle"
        let filled = question.allowsSeveral ? "checkmark.square.fill" : "largecircle.fill.circle"
        return RowButton(isSelected: isChosen, action: { choose(option, in: question) }) {
            Image(systemName: isChosen ? filled : shape)
                .foregroundStyle(isChosen ? Theme.blue : Theme.muted)
            Text(option.label)
            if let description = option.description {
                Text(description).foregroundStyle(Theme.muted)
            }
        }
        .font(.system(size: 13))
    }

    private func choose(_ option: QuestionOption, in question: Question) {
        var options = chosen[question.id] ?? []
        if options.remove(option.id) == nil {
            if !question.allowsSeveral { options = [] }
            options.insert(option.id)
        }
        chosen[question.id] = options
    }

    private func text(for question: Question) -> Binding<String> {
        Binding {
            texts[question.id] ?? ""
        } set: {
            texts[question.id] = $0
        }
    }

    private func written(for question: Question) -> String? {
        let text = (texts[question.id] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : text
    }

    private var isComplete: Bool {
        questions.allSatisfy { chosen[$0.id]?.isEmpty == false || written(for: $0) != nil }
    }

    private func send() {
        guard isComplete else { return }
        answer(
            questions.map { question in
                let options = question.options.map(\.id).filter {
                    chosen[question.id]?.contains($0) ?? false
                }
                return QuestionAnswer(
                    questionId: question.id, optionIds: options, text: written(for: question))
            })
    }
}

/// Puts buttons beside each other, and on a new line when they do not fit.
struct FlowLayout: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(
        proposal: ProposedViewSize, subviews: Subviews, cache: inout Void
    ) -> CGSize {
        place(subviews, in: proposal.width ?? .infinity).size
    }

    func placeSubviews(
        in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void
    ) {
        for (subview, frame) in zip(subviews, place(subviews, in: bounds.width).frames) {
            subview.place(
                at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY),
                proposal: ProposedViewSize(frame.size))
        }
    }

    private func place(_ subviews: Subviews, in width: CGFloat) -> (
        frames: [CGRect], size: CGSize
    ) {
        var frames: [CGRect] = []
        var (x, y, rowHeight, widest): (CGFloat, CGFloat, CGFloat, CGFloat) = (0, 0, 0, 0)
        for subview in subviews {
            var size = subview.sizeThatFits(.unspecified)
            if size.width > width {
                // Wider than a whole row, so it gets the row and wraps its text.
                size = subview.sizeThatFits(ProposedViewSize(width: width, height: nil))
            }
            if x > 0, x + size.width > width {
                x = 0
                y += rowHeight + spacing
                rowHeight = 0
            }
            frames.append(CGRect(origin: CGPoint(x: x, y: y), size: size))
            widest = max(widest, x + size.width)
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
        }
        return (frames, CGSize(width: widest, height: y + rowHeight))
    }
}

/// The plan an agent proposes before it changes anything.
private struct PlanView: View {
    let plan: ProposedPlan
    let answer: (_ approved: Bool, _ words: String?) -> Void
    @State private var note = ""

    var body: some View {
        RequestTitle(text: "Is this plan all right?")
        MarkdownView(text: plan.text)
        TextField("Anything to add or change?", text: $note, axis: .vertical)
            .lineLimit(1...6)
            .modifier(FieldBox())
        HStack(spacing: 8) {
            Button("Go ahead") { answer(true, words) }
                .buttonStyle(PrimaryButton())
            Button("Change it") { answer(false, words) }
                .buttonStyle(SecondaryButton())
                .disabled(words == nil)
        }
    }

    private var words: String? {
        let text = note.trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : text
    }
}
