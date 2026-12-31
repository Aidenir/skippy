import SkipperCore
import Testing

@Suite struct FileTests {
    @Test(arguments: [
        ("src/main.rs", "src/main.rs", nil),
        ("./src/main.rs:12", "src/main.rs", 12),
        ("src/main.rs:12:5", "src/main.rs", 12),
        ("src/main.rs#L7-L9", "src/main.rs", 7),
        ("/work/shop/a/../b.ts", "b.ts", nil),
        ("file:///work/shop/my%20notes.md", "my notes.md", nil),
    ] as [(String, String, Int?)])
    func aFileNamedInAChatIsFound(text: String, path: String, line: Int?) {
        #expect(FileMention(text, in: "/work/shop") == FileMention(path: path, line: line))
    }

    @Test(arguments: [
        "/etc/passwd", "/work/shopping/a.ts", "../a.ts", "a/../../b.ts", "~/a.ts", "/work/shop", "",
    ])
    func aFileOutsideTheFolderIsNot(text: String) {
        #expect(FileMention(text, in: "/work/shop") == nil)
    }

    @Test func onlyFileNamesBecomeLinks() {
        for name in ["src/main.rs", "a.ts:12", "README.md", "Makefile", "docs/.gitignore", "../x.py"] {
            #expect(FileMention.looksLikeFile(name), "\(name)")
        }
        for name in [
            "origin/main", "npm test", "total", "card.cents", "https://a.b/c.js", ".ts", "*.ts",
            "src/", "--config.json", "foo(a.rs)", "",
        ] {
            #expect(!FileMention.looksLikeFile(name), "\(name)")
        }
    }

    private func tokens(_ path: String, _ text: String) -> [String] {
        let units = Array(text.utf16)
        return (CodeLanguage(path: path)?.tokens(in: text) ?? []).map {
            "\($0.kind) \(String(decoding: units[$0.range], as: UTF16.self))"
        }
    }

    @Test func codeGetsColors() {
        #expect(
            tokens("a.swift", "let é = \"a\\\"b\" // 😀 let\nx1 + 2.5")
                == ["keyword let", "string \"a\\\"b\"", "comment // 😀 let", "number 2.5"])
        #expect(
            tokens("a.rs", "fn f<'a>(x: &'a str) { 'x' '\\n' /* fn")
                == ["keyword fn", "string 'x'", "string '\\n'", "comment /* fn"])
        #expect(
            tokens("a.yml", "a: don't # it's\nurl: http://x#y\nb: 'c'")
                == ["comment # it's", "string 'c'"])
        #expect(tokens("a.py", "\"\"\"a\nb\"\"\" def") == ["string \"\"\"a\nb\"\"\"", "keyword def"])
        #expect(tokens("a.sql", "SELECT 'a") == ["keyword SELECT", "string 'a"])
        // A string that is not closed yet does not color the rest of the file.
        #expect(tokens("a.js", "'a\nif") == ["string 'a", "keyword if"])
        #expect(CodeLanguage(path: "notes.txt") == nil)
    }

    @Test func theTabKeyFollowsTheFile() {
        #expect("a\n\tb".indentation == "\t")
        #expect("a\r\n    b\r\n  c".indentation == "  ")
        #expect("/*\n * a\n */\nb".indentation == "\t")
    }
}
