import SkipperCore
import SkipperProtocol
import SwiftUI

/// In the chat: what the user allowed or took back, with a way to undo it.
struct StandingAnswerNotice: View {
    let note: StandingAnswerNote
    @Environment(AppModel.self) private var model

    var body: some View {
        HStack(spacing: 10) {
            Label(text, systemImage: note.removed ? "arrow.uturn.backward" : "checkmark.shield")
                .foregroundStyle(Theme.muted)
            if isInForce {
                Button("Undo") { model.takeBack(note.answer) }.buttonStyle(.link)
            }
        }
        .font(.system(size: 13))
    }

    private var isInForce: Bool {
        !note.removed && model.session?.overview.standingAnswers[note.answer.id] != nil
    }

    private var text: String {
        let place = model.session?.overview.name(of: note.answer.place)
        let what = [note.answer.summary, place].compactMap(\.self).joined(separator: ", ")
        return note.removed ? "Taken back: \(what)" : what
    }
}

/// Everything that holds in one place, each with a way to take it back.
struct StandingAnswerList: View {
    let answers: [StandingAnswer]
    let overview: Overview
    let remove: (StandingAnswer) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(answers, id: \.id) { answer in
                HStack(alignment: .firstTextBaseline, spacing: 10) {
                    VStack(alignment: .leading, spacing: 3) {
                        Text(answer.summary)
                        Text(detail(of: answer))
                            .font(.system(size: 12)).foregroundStyle(Theme.muted).lineLimit(2)
                    }
                    Spacer(minLength: 8)
                    Button("Take back") { remove(answer) }.buttonStyle(.link)
                }
                .font(.system(size: 13))
            }
        }
    }

    private func detail(of answer: StandingAnswer) -> String {
        let words = answer.words.map { "You wrote: “\($0.text)”" }
        return [overview.name(of: answer.place)?.capitalizingFirst, words].compactMap(\.self)
            .joined(separator: ". ")
    }
}

extension String {
    fileprivate var capitalizingFirst: String { prefix(1).uppercased() + dropFirst() }
}

extension AppModel {
    func takeBack(_ answer: StandingAnswer) {
        perform(.removeStandingAnswer(RemoveStandingAnswer(standingAnswerId: answer.id)))
    }
}
