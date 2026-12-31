import SkipperCore
import SkipperProtocol
import SwiftUI

/// Something that Skipper leaves to the user, with the choices as buttons.
struct DecisionCard: View {
    let decision: Decision
    @Environment(AppModel.self) private var model
    @State private var isAnswering = false

    var body: some View {
        CardBox {
            place
            RequestTitle(text: decision.text)
            let quotes = decision.quotes ?? []
            QuotesView(quotes: quotes.isEmpty ? [decision.quote].compactMap(\.self) : quotes)
            // Beside quotes, it only repeats their links for older apps.
            if quotes.isEmpty, let details = decision.details { MarkdownView(text: details) }
            ForEach(decision.options, id: \.id) { option in
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    let button = Button(option.label) { answer(option) }
                    // The first one is what Skipper suggests.
                    if option.id == decision.options.first?.id {
                        button.buttonStyle(PrimaryButton())
                    } else {
                        button.buttonStyle(SecondaryButton())
                    }
                    if let description = option.description {
                        Text(description).font(.system(size: 12)).foregroundStyle(Theme.muted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
        .disabled(isAnswering)
    }

    /// The task or project it is about, and the pull request.
    @ViewBuilder private var place: some View {
        let overview = model.session?.overview
        let task = decision.taskId.flatMap { overview?.tasks[$0] }
        let project = decision.projectId.flatMap { overview?.projects[$0] }
        let pullRequest = decision.pullRequestId.flatMap { overview?.pullRequests[$0] }
        if task != nil || project != nil || pullRequest != nil {
            HStack(spacing: 8) {
                if let task {
                    Button(task.title) { model.open(task) }.buttonStyle(.link)
                } else if let project {
                    Button(project.name) { model.destination = .chat(project.chatId) }
                        .buttonStyle(.link)
                }
                if let pullRequest {
                    WebLink(text: "#\(pullRequest.number)", url: pullRequest.url)
                }
            }
            .font(.system(size: 12))
        }
    }

    private func answer(_ option: QuestionOption) {
        guard let session = model.session else { return }
        isAnswering = true
        Task {
            let command = Command.answerDecision(
                AnswerDecision(decisionId: decision.id, optionId: option.id))
            if case .failed(let failure) = await session.perform(command) {
                model.alert = failure.message
                isAnswering = false
            }
        }
    }
}

/// Long ones scroll on their own, so that the buttons below them stay in reach.
private struct QuotesView: View {
    let quotes: [Quote]

    /// About how many lines they take.
    private var lines: Int {
        quotes.reduce(0) { sum, quote in
            quote.text.split(separator: "\n", omittingEmptySubsequences: false)
                .reduce(sum + 2) { $0 + 1 + $1.count / 80 }
        }
    }

    var body: some View {
        if lines > 20 {
            ScrollView { list.padding(.trailing, 12) }.frame(height: 300)
        } else if !quotes.isEmpty {
            list
        }
    }

    private var list: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(quotes.indices, id: \.self) { QuoteView(quote: quotes[$0]) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Someone else's words, kept apart from Skipper's own.
private struct QuoteView: View {
    let quote: Quote

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text("\(quote.author) wrote")
                if let url = quote.url { WebLink(text: "Show", url: url) }
            }
            .font(.system(size: 12)).foregroundStyle(Theme.muted)
            // Plain text, so that it cannot dress up as something else.
            Text(verbatim: quote.text).font(.system(size: 13)).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.leading, 12)
        .overlay(alignment: .leading) { Rectangle().fill(Theme.strongLine).frame(width: 2) }
    }
}
