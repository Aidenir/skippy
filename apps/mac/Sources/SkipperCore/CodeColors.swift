import Foundation

/// A piece of code that gets a color. The rest stays plain.
public struct CodeToken: Equatable, Sendable {
    public enum Kind: Sendable {
        case comment, string, number, keyword
    }

    public let kind: Kind
    /// Counted in UTF-16, as text views do.
    public let range: Range<Int>
}

/// What the editor knows about a language: enough for colors, and nothing more.
public struct CodeLanguage: Sendable {
    fileprivate var lineComments: [String] = []
    fileprivate var blockComment: (start: String, end: String)?
    /// Longer ones first. The second value says whether it can go on after the end of a line.
    fileprivate var strings: [(mark: String, isMultiline: Bool)] = []
    fileprivate var keywords: Set<String> = []
    fileprivate var ignoresCase = false
    /// `'a` is not the start of a string in Rust.
    fileprivate var hasLifetimes = false

    /// Nil when the file has no colors.
    public init?(path: String) {
        let name = fileName(path)
        let type = name.split(separator: ".").last.map { $0.lowercased() } ?? ""
        let key = Self.wholeNames.contains(name) ? "sh" : type
        guard let found = Self.byExtension[key] else { return nil }
        self = found
    }

    private init(
        line: [String] = [], block: (start: String, end: String)? = nil,
        strings: [(mark: String, isMultiline: Bool)] = [], _ keywords: String = "",
        ignoresCase: Bool = false, hasLifetimes: Bool = false
    ) {
        lineComments = line
        blockComment = block
        self.strings = strings
        self.keywords = Set(keywords.split(separator: " ").map(String.init))
        self.ignoresCase = ignoresCase
        self.hasLifetimes = hasLifetimes
    }

    /// Files that are known by their whole name.
    static let wholeNames: Set<String> = [
        "Makefile", "Dockerfile", "Justfile", "Gemfile", "Rakefile", "Procfile", ".gitignore",
        ".env", ".bashrc", ".zshrc",
    ]

    static let knownExtensions = Set(byExtension.keys).union([
        "md", "markdown", "txt", "html", "htm", "xml", "svg", "vue", "svelte", "plist", "csv",
        "lock", "log", "graphql", "proto", "ipynb", "rst",
    ])

    private static let byExtension: [String: CodeLanguage] = {
        let quotes = [("\"", false), ("'", false)]
        let slashes = (start: "/*", end: "*/")
        let script = CodeLanguage(
            line: ["//"], block: slashes, strings: quotes + [("`", true)],
            """
            abstract any as async await boolean break case catch class const continue debugger \
            declare default delete do else enum export extends false finally for from function get \
            if implements import in infer instanceof interface keyof let namespace never new null \
            number of private protected public readonly return satisfies set static string super \
            switch this throw true try type typeof undefined unknown var void while yield
            """)
        let c = CodeLanguage(
            line: ["//"], block: slashes, strings: quotes,
            """
            auto bool break case catch char class const constexpr continue default define delete do \
            double else endif enum explicit export extern false final float for friend goto if ifdef \
            ifndef include inline int long namespace new noexcept nullptr operator override pragma \
            private protected public register return short signed sizeof static struct switch \
            template this throw true try typedef typename union unsigned using virtual void volatile \
            while
            """)
        let shell = CodeLanguage(
            line: ["#"], strings: [("\"", true), ("'", true)],
            """
            break case continue do done elif else esac eval exec exit export fi for function if in \
            local readonly return select set shift then trap unset until while
            """)
        let data = CodeLanguage(line: ["#"], strings: quotes, "false no null off on true yes")
        let css = CodeLanguage(line: ["//"], block: slashes, strings: quotes)
        let java = """
            abstract as boolean break byte case catch char class companion const continue data \
            default do double else enum extends false final finally float for fun if implements \
            import in instanceof int interface internal is lateinit long native new null object open \
            override package private protected public record return sealed short static super \
            suspend switch synchronized this throw throws transient true try val var void volatile \
            when while
            """
        let jvm = CodeLanguage(
            line: ["//"], block: slashes, strings: [("\"\"\"", true)] + quotes, java)
        let languages: [(String, CodeLanguage)] = [
            (
                "swift",
                CodeLanguage(
                    line: ["//"], block: slashes, strings: [("\"\"\"", true), ("\"", false)],
                    """
                    actor any as associatedtype async await break case catch class continue default \
                    defer deinit do else enum extension fallthrough false fileprivate final for func \
                    guard if import in indirect init inout internal is isolated lazy let mutating nil \
                    nonisolated open operator override package private protocol public repeat rethrows \
                    return self Self some static struct subscript super switch throw throws true try \
                    typealias unowned var weak where while
                    """)
            ),
            (
                "rs",
                CodeLanguage(
                    line: ["//"], block: slashes, strings: [("\"", true), ("'", false)],
                    """
                    as async await break const continue crate dyn else enum extern false fn for if \
                    impl in let loop match mod move mut pub ref return self Self static struct super \
                    trait true type unsafe use where while
                    """, hasLifetimes: true)
            ),
            ("js jsx ts tsx mjs cjs mts cts", script),
            ("c h cc cpp cxx hpp hh m mm", c),
            ("java kt kts scala groovy gradle", jvm),
            (
                "cs",
                CodeLanguage(
                    line: ["//"], block: slashes, strings: quotes,
                    java + " async await base bool decimal delegate event foreach get init namespace "
                        + "out params partial readonly ref set string struct using virtual yield")
            ),
            (
                "go",
                CodeLanguage(
                    line: ["//"], block: slashes, strings: quotes + [("`", true)],
                    """
                    any bool break byte case chan const continue default defer else error fallthrough \
                    false for func go goto if import int interface iota map nil package range return \
                    rune select string struct switch true type var
                    """)
            ),
            (
                "py",
                CodeLanguage(
                    line: ["#"], strings: [("\"\"\"", true), ("'''", true)] + quotes,
                    """
                    False None True and as assert async await break case class continue def del elif \
                    else except finally for from global if import in is lambda match nonlocal not or \
                    pass raise return self try while with yield
                    """)
            ),
            (
                "rb",
                CodeLanguage(
                    line: ["#"], strings: quotes,
                    """
                    alias and begin break case class def do else elsif end ensure false for if in \
                    module next nil not or redo rescue retry return self super then true undef unless \
                    until when while yield
                    """)
            ),
            (
                "php",
                CodeLanguage(
                    line: ["//", "#"], block: slashes, strings: quotes,
                    java + " array echo elseif endforeach endif fn foreach function global include "
                        + "namespace require trait use")
            ),
            ("sh bash zsh fish", shell),
            ("yml yaml toml ini conf cfg env properties", data),
            ("json jsonc json5", CodeLanguage(
                line: ["//"], block: slashes, strings: [("\"", false)], "false null true")),
            ("css scss less", css),
            (
                "sql",
                CodeLanguage(
                    line: ["--"], block: slashes, strings: [("'", true), ("\"", false)],
                    """
                    add all alter and as asc begin between by cascade case check column commit \
                    constraint create default delete desc distinct drop else end exists false foreign \
                    from full group having if in index inner insert into is join key left like limit \
                    not null offset on or order outer primary references returning right rollback \
                    select set table then transaction true union unique update values view when where \
                    with
                    """, ignoresCase: true)
            ),
            (
                "lua",
                CodeLanguage(
                    line: ["--"], strings: quotes,
                    """
                    and break do else elseif end false for function goto if in local nil not or repeat \
                    return then true until while
                    """)
            ),
        ]
        var all: [String: CodeLanguage] = [:]
        for (names, language) in languages {
            for name in names.split(separator: " ") { all[String(name)] = language }
        }
        return all
    }()

    /// Finds the pieces that get a color, in order.
    public func tokens(in text: String) -> [CodeToken] {
        var scanner = CodeScanner(text: Array(text.utf16), language: self)
        return scanner.scan()
    }
}

private struct CodeScanner {
    let text: [UInt16]
    let language: CodeLanguage
    private var index = 0
    private var tokens: [CodeToken] = []

    private static let newline = UInt16(10)
    private static let backslash = UInt16(92)
    private static let apostrophe = UInt16(39)

    private let lineComments: [[UInt16]]
    private let blockComment: (start: [UInt16], end: [UInt16])?
    private let strings: [(mark: [UInt16], isMultiline: Bool)]

    init(text: [UInt16], language: CodeLanguage) {
        self.text = text
        self.language = language
        lineComments = language.lineComments.map { Array($0.utf16) }
        blockComment = language.blockComment.map { (Array($0.start.utf16), Array($0.end.utf16)) }
        strings = language.strings.map { (Array($0.mark.utf16), $0.isMultiline) }
    }

    mutating func scan() -> [CodeToken] {
        while index < text.count {
            let start = index
            if let kind = next() { tokens.append(CodeToken(kind: kind, range: start..<index)) }
        }
        return tokens
    }

    /// Goes past the next piece, and says what it was.
    private mutating func next() -> CodeToken.Kind? {
        if let blockComment, isAt(blockComment.start) {
            index += blockComment.start.count
            while index < text.count, !isAt(blockComment.end) { index += 1 }
            index = min(text.count, index + blockComment.end.count)
            return .comment
        }
        if lineComments.contains(where: startsComment) {
            while index < text.count, text[index] != Self.newline { index += 1 }
            return .comment
        }
        if let string = strings.first(where: { isAt($0.mark) }), startsString(string.mark) {
            skipString(string.mark, isMultiline: string.isMultiline)
            return .string
        }
        guard Self.isWord(text[index]) else {
            index += 1
            return nil
        }
        return word()
    }

    /// `#` in the middle of a word, such as in a link, does not start a comment.
    private func startsComment(_ mark: [UInt16]) -> Bool {
        guard isAt(mark) else { return false }
        guard mark == [35], index > 0 else { return true }
        return [9, 10, 13, 32, 59].contains(text[index - 1])
    }

    private func startsString(_ mark: [UInt16]) -> Bool {
        guard mark == [Self.apostrophe] else { return true }
        if language.hasLifetimes {
            // A character, such as 'a' or '\n'. Anything else is a lifetime.
            guard index + 2 < text.count else { return false }
            if text[index + 1] == Self.backslash { return true }
            let isPair = (0xd800..<0xdc00).contains(text[index + 1])
            let end = index + (isPair ? 3 : 2)
            return end < text.count && text[end] == Self.apostrophe
        }
        return true
    }

    private mutating func skipString(_ mark: [UInt16], isMultiline: Bool) {
        index += mark.count
        while index < text.count {
            if text[index] == Self.backslash {
                index = min(text.count, index + 2)
            } else if isAt(mark) {
                index += mark.count
                return
            } else if text[index] == Self.newline, !isMultiline {
                return
            } else {
                index += 1
            }
        }
    }

    /// Takes apostrophes in words along, so that `don't` does not start a string.
    private mutating func word() -> CodeToken.Kind? {
        let start = index
        let isNumber = Self.isDigit(text[start])
        while index < text.count {
            let isPoint = isNumber && text[index] == 46 && index + 1 < text.count
                && Self.isDigit(text[index + 1])
            guard Self.isWord(text[index]) || isPoint else { break }
            index += 1
        }
        if isNumber { return .number }
        let word = String(decoding: text[start..<index], as: UTF16.self)
        if language.keywords.contains(language.ignoresCase ? word.lowercased() : word) {
            return .keyword
        }
        if index + 1 < text.count, text[index] == Self.apostrophe, index - start > 2,
            Self.isWord(text[index + 1])
        {
            index += 1
        }
        return nil
    }

    private func isAt(_ mark: [UInt16]) -> Bool {
        guard index + mark.count <= text.count else { return false }
        for offset in mark.indices where text[index + offset] != mark[offset] { return false }
        return true
    }

    private static func isDigit(_ unit: UInt16) -> Bool { (48...57).contains(unit) }

    private static func isWord(_ unit: UInt16) -> Bool {
        isDigit(unit) || (65...90).contains(unit) || (97...122).contains(unit) || unit == 95
            || unit >= 0xaa
    }
}
