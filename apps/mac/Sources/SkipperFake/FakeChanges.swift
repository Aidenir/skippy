import SkipperProtocol

/// The example server has the same changes everywhere.
extension FakeServer {
    static let changedFiles = ChangedFiles(files: changes.map(\.file), hasMore: false)

    static func fileChange(_ query: FileChangeQuery) -> QueryOutcome {
        changes.first { $0.file.path == query.path }.map { .fileChange($0) }
            ?? .failed(Failure(reason: .notFound, message: "That file has not changed."))
    }

    private static let changes: [FileChange] = [
        FileChange(
            file: ChangedFile(
                path: "src/gift-cards/balance.ts", oldPath: nil, kind: .modified, addedLines: 4,
                removedLines: 2, uncommitted: false),
            content: .text(
                TextChange(hunks: [
                    Hunk(
                        oldStart: 9, newStart: 9, heading: nil,
                        lines: lines(
                            """
                             // An order never takes more than the card has.
                             export function spend(card: Balance, order: Order): Balance {
                            -  return { ...card, cents: card.cents - order.total };
                            +  const used = Math.min(card.cents, order.total);
                            +  return { ...card, cents: card.cents - used };
                             }
                            """)),
                    Hunk(
                        oldStart: 18, newStart: 19,
                        heading: "export function describe(card: Balance): string {",
                        lines: lines(
                            """
                               if (card.cents === 0) {
                            -    return "Empty";
                            +    // Shown in the account and at checkout.
                            +    return "This gift card is empty";
                               }
                            """)),
                ]))),
        FileChange(
            file: ChangedFile(
                path: "src/checkout.ts", oldPath: nil, kind: .added, addedLines: 1,
                removedLines: 0, uncommitted: false),
            content: .text(
                TextChange(hunks: [
                    Hunk(
                        oldStart: 0, newStart: 1, heading: nil,
                        lines: lines("+export { spend } from \"./gift-cards/balance\";"))
                ]))),
        FileChange(
            file: ChangedFile(
                path: "public/logo.png", oldPath: nil, kind: .modified, addedLines: nil,
                removedLines: nil, uncommitted: false), content: .binary),
    ]

    /// Lines as git writes them, with a sign in front.
    private static func lines(_ text: String) -> [ChangedLine] {
        text.split(separator: "\n", omittingEmptySubsequences: false).map { line in
            let kind: LineKind =
                switch line.first {
                case "+": .added
                case "-": .removed
                default: .unchanged
                }
            return ChangedLine(kind: kind, text: String(line.dropFirst()))
        }
    }
}
