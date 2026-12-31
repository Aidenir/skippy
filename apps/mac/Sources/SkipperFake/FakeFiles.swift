import Foundation
import SkipperProtocol

/// The files of the example server. Every chat there has the same ones.
public struct FakeFiles: Sendable {
    public var texts = Self.example
    /// Named, but not opened.
    private let binary: Set<String> = ["public/logo.png"]

    fileprivate func entries(in folder: String) -> [FolderEntry]? {
        let start = folder.isEmpty ? "" : folder + "/"
        var isFolder: [String: Bool] = [:]
        for path in Array(texts.keys) + binary where path.hasPrefix(start) {
            let parts = path.dropFirst(start.count).split(separator: "/", maxSplits: 1)
            isFolder[String(parts[0])] = parts.count > 1
        }
        if isFolder.isEmpty { return nil }
        return isFolder.map { FolderEntry(name: $0.key, isFolder: $0.value) }
            .sorted { ($0.isFolder ? 0 : 1, $0.name) < ($1.isFolder ? 0 : 1, $1.name) }
    }

    fileprivate func content(of path: String) -> FileContent? {
        if binary.contains(path) { return .binary }
        return texts[path].map { .text(TextFile(text: $0, version: Self.version($0))) }
    }

    fileprivate static func version(_ text: String) -> String {
        Data(text.utf8).base64EncodedString()
    }

    private static let example = [
        "README.md": "# Shop\n\nRun `npm run dev` and open http://localhost:3000.\n",
        "package.json": """
        {
          "name": "shop",
          "private": true,
          "scripts": {
            "dev": "vite",
            "test": "vitest"
          }
        }

        """,
        "src/orders.ts": "export type Order = { id: string; total: number };\n",
        "src/checkout.ts": "export { spend } from \"./gift-cards/balance\";\n",
        "src/gift-cards/balance.ts": """
        import type { Order } from "../orders";

        /** What is left on a gift card, in cents. */
        export interface Balance {
          code: string;
          cents: number;
        }

        // An order never takes more than the card has.
        export function spend(card: Balance, order: Order): Balance {
          const used = Math.min(card.cents, order.total);
          return { ...card, cents: card.cents - used };
        }

        export function describe(card: Balance): string {
          if (card.cents === 0) {
            return "This gift card is empty";
          }
          return `${(card.cents / 100).toFixed(2)} left on ${card.code}`;
        }

        """,
        "src/gift-cards/balance.test.ts": """
        import { expect, test } from "vitest";
        import { spend } from "./balance";

        test("an order never takes more than the card has", () => {
          const card = { code: "ABCD", cents: 500 };
          expect(spend(card, { id: "1", total: 900 }).cents).toBe(0);
        });

        """,
    ]
}

extension FakeServer {
    private static let missing = Failure(
        reason: .notFound, message: "That is not there any more.")

    func listFolder(_ query: ListFolderQuery) -> QueryOutcome {
        guard let entries = files.entries(in: query.path) else { return .failed(Self.missing) }
        return .folder(FolderContents(entries: entries, hasMore: false))
    }

    func readFile(_ query: ReadFileQuery) -> QueryOutcome {
        files.content(of: query.path).map { .file($0) } ?? .failed(Self.missing)
    }

    func saveFile(_ file: SaveFile) -> CommandOutcome {
        let there = files.texts[file.path].map(FakeFiles.version)
        let new = FakeFiles.version(file.text)
        if there != new {
            guard there == file.version else { return .fileChanged(FileChanged(version: there)) }
            files.texts[file.path] = file.text
        }
        return .fileSaved(FileSaved(version: new))
    }

    /// Does what an agent does when it edits a file, or deletes it.
    public func change(file path: String, to text: String?) {
        files.texts[path] = text
    }
}
