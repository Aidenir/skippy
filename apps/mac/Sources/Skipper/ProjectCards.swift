import AppKit
import SkipperCore
import SkipperProtocol
import SwiftUI

/// Asks once whether agents may start in a repository.
struct TrustCard: View {
    let repository: Repository
    @Environment(AppModel.self) private var model

    var body: some View {
        CardBox {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                StatusIcon(mark: .needsYou, size: 16)
                    .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 3 }
                Text("May agents work in “\(repository.name)”?")
                    .font(.system(size: 14, weight: .semibold))
            }
            Text(
                "Its scripts and hooks can run on the server without asking. Say yes only if you trust what is in it. Until you decide, no agent starts in this \(ProjectWord.one)."
            )
            .font(.system(size: 13)).foregroundStyle(Theme.muted)
            .fixedSize(horizontal: false, vertical: true)
            Text(repository.folder)
                .font(.system(size: 12, design: .monospaced)).foregroundStyle(Theme.muted)
                .textSelection(.enabled)
            HStack(spacing: 8) {
                Button("Trust it") { decide(true) }.buttonStyle(PrimaryButton())
                Button("Don’t trust it") { decide(false) }.buttonStyle(SecondaryButton())
            }
        }
    }

    private func decide(_ trusted: Bool) {
        model.perform(
            .trustRepository(TrustRepository(repositoryId: repository.id, trusted: trusted)))
    }
}

/// Finished work that is only on the server, so Skipper did not clean it up.
struct KeptWorkCard: View {
    let worktree: Worktree
    let kept: KeptWorktree
    @Environment(AppModel.self) private var model

    private var task: ProjectTask? {
        worktree.taskId.flatMap { model.session?.overview.tasks[$0] }
    }

    var body: some View {
        CardBox {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                StatusIcon(mark: .needsYou, size: 16)
                    .alignmentGuide(.firstTextBaseline) { $0[.bottom] - 3 }
                Text("“\(task?.title ?? worktree.branch)” is over, but not all of it was pushed")
                    .font(.system(size: 14, weight: .semibold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            Text(kept.message)
                .font(.system(size: 13)).foregroundStyle(Theme.muted)
                .fixedSize(horizontal: false, vertical: true)
            Text(worktree.folder)
                .font(.system(size: 12, design: .monospaced)).foregroundStyle(Theme.muted)
                .textSelection(.enabled)
            Text("Skipper removes the folder by itself once everything in it is pushed.")
                .font(.system(size: 12)).foregroundStyle(Theme.muted)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 12) {
                if let task {
                    Button("Open the task") { model.open(task) }.buttonStyle(PrimaryButton())
                }
                Button("Check again") {
                    model.perform(
                        .removeWorktree(RemoveWorktree(worktreeId: worktree.id, discard: nil)))
                }
                .buttonStyle(SecondaryButton())
                if let snapshot = kept.snapshot {
                    Button("Delete it anyway…") {
                        model.confirmDiscard(worktree, kept.message, snapshot: snapshot)
                    }
                    .buttonStyle(SecondaryButton())
                }
            }
            ShowChangesButton(source: .worktree(worktree.id), task: task)
        }
    }
}

extension AppModel {
    /// The server only deletes what the user saw here. If more has changed, it asks again.
    func confirmDiscard(_ worktree: Worktree, _ message: String, snapshot: String) {
        confirmation = Confirmation(
            title: "Delete this folder and what is only in it?",
            message:
                "\(message) Changes that are not committed are lost. Commits stay in the repository, on the branch \(worktree.branch).",
            button: "Delete"
        ) { [weak self] in
            self?.perform(
                .removeWorktree(
                    RemoveWorktree(worktreeId: worktree.id, discard: snapshot)))
        }
    }
}

/// A pull request, what keeps it from being merged, and the button that merges it.
struct PullRequestCard: View {
    let pullRequest: PullRequest
    var showsTask = false
    @Environment(AppModel.self) private var model

    var body: some View {
        CardBox {
            let task = showsTask
                ? pullRequest.taskId.flatMap { model.session?.overview.tasks[$0] } : nil
            if let task {
                Button(task.title) { model.open(task) }
                    .buttonStyle(.link)
                    .font(.system(size: 12))
            }
            if task?.title != pullRequest.title {
                Text(pullRequest.title).font(.system(size: 13, weight: .semibold))
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 6) {
                WebLink(text: "#\(pullRequest.number)", url: pullRequest.url)
                Text("in \(pullRequest.repository.name)").foregroundStyle(Theme.muted)
                    .lineLimit(1)
            }
            VStack(alignment: .leading, spacing: 4) {
                Text(pullRequest.summary.asSentence)
                    .foregroundStyle(color)
                if let problem = pullRequest.problem {
                    Text(problem).foregroundStyle(Theme.muted)
                }
                ForEach(pullRequest.reasonsToWait.dropFirst(), id: \.self) {
                    Text($0.asSentence).foregroundStyle(Theme.muted)
                }
                if let fix = pullRequest.fix, pullRequest.isOpen {
                    HStack(spacing: 6) {
                        if fix.state == .working { StatusIcon(mark: .working, size: 12) }
                        Text(fix.summary)
                    }
                    .foregroundStyle(fix.state == .needsYou ? Theme.blue : Theme.muted)
                }
                if let checks = pullRequest.details?.checksSummary, pullRequest.isOpen {
                    Text(checks).foregroundStyle(Theme.muted)
                }
                if case .failed(let failure) = pullRequest.merge {
                    Text("Not merged. \(failure.message)").foregroundStyle(Theme.red)
                }
            }
            if pullRequest.details != nil {
                ShowChangesButton(
                    source: .pullRequest(pullRequest.id),
                    task: pullRequest.taskId.flatMap { model.session?.overview.tasks[$0] })
            }
            if pullRequest.isReady { MergeButton(pullRequest: pullRequest) }
        }
        .font(.system(size: 12))
    }

    private var color: Color {
        if pullRequest.isReady { return Theme.green }
        guard pullRequest.problem == nil, let details = pullRequest.details else {
            return Theme.muted
        }
        if details.state == .merged { return Theme.purple }
        let isStuck = details.blockers.contains(.checksFailed) || details.blockers.contains(.conflicts)
        return details.state == .open && isStuck ? Theme.red : Theme.text
    }
}

/// Merges the way the repository prefers. Other ways it allows are in the context menu.
struct MergeButton: View {
    let pullRequest: PullRequest
    @Environment(AppModel.self) private var model

    var body: some View {
        if let details = pullRequest.details,
            let method = details.defaultMergeMethod ?? details.mergeMethods.first
        {
            Button("Merge #\(pullRequest.number)") {
                model.confirmMerge(pullRequest, with: method)
            }
            .buttonStyle(PrimaryButton())
            .contextMenu {
                ForEach(details.mergeMethods, id: \.self) { method in
                    Button(name(of: method)) { model.confirmMerge(pullRequest, with: method) }
                }
            }
        }
    }

    private func name(of method: MergeMethod) -> String {
        switch method {
        case .merge: "Merge with a merge commit"
        case .squash: "Squash into one commit"
        case .rebase: "Rebase"
        }
    }
}

/// The ticket's key, which opens it in Linear.
struct TicketLink: View {
    let ticket: Ticket

    var body: some View {
        WebLink(text: ticket.key, url: ticket.url)
            .help("\(ticket.title), \(ticket.state.name)")
    }
}

/// Text that comes from a server, so only links to web pages open.
struct WebLink: View {
    let text: String
    let url: String

    var body: some View {
        if let link = URL(string: url), link.scheme == "https" {
            Button(text) { NSWorkspace.shared.open(link) }.buttonStyle(.link)
        } else {
            Text(text)
        }
    }
}

struct CardBox<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 10) { content }
            .padding(14)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Theme.card, in: .rect(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(Theme.line))
    }
}
