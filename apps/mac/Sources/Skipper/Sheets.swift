import SkipperCore
import SkipperProtocol
import SwiftUI

struct FieldBox: ViewModifier {
    func body(content: Content) -> some View {
        content
            .textFieldStyle(.plain)
            .font(.system(size: 13))
            .padding(10)
            .background(Theme.panel, in: .rect(cornerRadius: 8))
            .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Theme.strongLine))
    }
}

/// The text above a field.
struct FieldLabel: View {
    let text: String

    var body: some View {
        Text(text).font(.system(size: 12)).foregroundStyle(Theme.muted)
    }
}

/// The last row of a sheet.
struct SheetButtons: View {
    let action: String
    let isEnabled: Bool
    let run: () -> Void
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        HStack {
            Spacer()
            Button("Cancel") { dismiss() }
                .buttonStyle(SecondaryButton())
                .keyboardShortcut(.cancelAction)
            Button(action, action: run)
                .buttonStyle(PrimaryButton())
                .keyboardShortcut(.defaultAction)
                .disabled(!isEnabled)
        }
    }
}

struct RenameView: View {
    let heading: String
    let command: (String) -> Command
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var title: String

    init(heading: String, title: String, command: @escaping (String) -> Command) {
        self.heading = heading
        self.command = command
        _title = State(initialValue: title)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(heading).font(.system(size: 16, weight: .semibold))
            TextField("Name", text: $title).modifier(FieldBox())
            SheetButtons(action: "Rename", isEnabled: !name.isEmpty) {
                model.perform(command(name))
                dismiss()
            }
        }
        .padding(20)
        .frame(width: 380)
        .background(Theme.card)
    }

    private var name: String { title.trimmingCharacters(in: .whitespacesAndNewlines) }
}

/// Makes a task, or changes one.
struct TaskEditor: View {
    let projectId: ProjectId
    let task: ProjectTask?
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss
    @State private var title: String
    @State private var description: String
    @State private var startsNow = true
    @State private var failure: String?
    @State private var isSaving = false

    init(projectId: ProjectId, task: ProjectTask?) {
        self.projectId = projectId
        self.task = task
        _title = State(initialValue: task?.title ?? "")
        _description = State(initialValue: task?.description ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(task == nil ? "New task" : "Edit task").font(.system(size: 16, weight: .semibold))
            VStack(alignment: .leading, spacing: 6) {
                FieldLabel(text: "What has to be done?")
                TextField("Title", text: $title).modifier(FieldBox())
            }
            VStack(alignment: .leading, spacing: 6) {
                FieldLabel(text: "Details for the agent")
                TextField("Optional", text: $description, axis: .vertical)
                    .lineLimit(4...10)
                    .modifier(FieldBox())
            }
            if task == nil { Toggle("Start an agent on it now", isOn: $startsNow) }
            if let failure {
                Text(failure).font(.system(size: 13)).foregroundStyle(Theme.red)
            }
            SheetButtons(
                action: task == nil ? "Add" : "Save", isEnabled: !isSaving && !name.isEmpty,
                run: save)
        }
        .padding(20)
        .frame(width: 480)
        .background(Theme.card)
    }

    private var name: String { title.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func save() {
        if let task {
            model.perform(
                .editTask(EditTask(taskId: task.id, title: name, description: description)))
            dismiss()
            return
        }
        isSaving = true
        Task {
            failure = await model.createTask(
                CreateTask(
                    projectId: projectId, parentId: nil, title: name, description: description,
                    ticketId: nil), startsNow: startsNow)
            isSaving = false
            if failure == nil { dismiss() }
        }
    }
}
