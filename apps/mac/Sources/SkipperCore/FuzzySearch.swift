import Foundation

/// A text split into words, prepared for many searches.
struct SearchableText: Sendable, Equatable {
    struct Word: Sendable, Equatable {
        /// Where it starts, counted in characters of the text.
        let start: Int
        /// Lowercase and without accents, one for each character.
        let letters: [Unicode.Scalar]
        /// One bit for each letter that is in it. Rare letters share bits.
        let kinds: UInt64

        init(start: Int, letters: [Unicode.Scalar]) {
            self.start = start
            self.letters = letters
            kinds = letters.reduce(0) { $0 | 1 << UInt64($1.value % 64) }
        }

        /// How many letters it needs at least that `other` does not have.
        func missing(in other: Word) -> Int {
            (kinds & ~other.kinds).nonzeroBitCount
        }
    }

    let words: [Word]

    init(_ text: String) {
        var words: [Word] = []
        var letters: [Unicode.Scalar] = []
        var start = 0
        func close() {
            if !letters.isEmpty { words.append(Word(start: start, letters: letters)) }
            letters = []
        }
        for (index, character) in text.enumerated() {
            guard character.isLetter || character.isNumber else {
                close()
                continue
            }
            if letters.isEmpty { start = index }
            letters.append(Self.plain(character))
        }
        close()
        self.words = words
    }

    private static func plain(_ character: Character) -> Unicode.Scalar {
        if character.isASCII { return character.lowercased().unicodeScalars.first! }
        let plain = String(character)
            .folding(options: [.caseInsensitive, .diacriticInsensitive], locale: nil)
        return plain.unicodeScalars.first ?? character.unicodeScalars.first!
    }
}

/// How well a search fits a text.
struct FuzzyMatch: Equatable {
    /// 100 when every word is there as it was typed.
    var score: Double
    /// The characters of the text that were searched for.
    var characters: Set<Int>
}

extension SearchableText {
    /// Every word of `query` has to be in the text or in one of `others`, in any order.
    /// It may be unfinished, have a typo, or lack letters.
    func match(_ query: SearchableText, or others: [SearchableText] = []) -> FuzzyMatch? {
        guard !query.words.isEmpty else { return nil }
        var total = 0.0
        var characters: Set<Int> = []
        var used: Set<Int> = []
        var last = -1
        var isInOrder = true
        for word in query.words {
            let own = best(for: word, except: used)
            // What is not in the title counts for less, because the user can't see why it is there.
            let other = others.lazy.compactMap { $0.best(for: word, except: [])?.score }
                .max().map { $0 * 0.8 }
            if let own, own.score >= other ?? 0 {
                total += own.score
                characters.formUnion(own.characters)
                used.formUnion(own.words)
                isInOrder = isInOrder && own.words.lowerBound > last
                last = own.words.lowerBound
            } else if let other {
                total += other
                isInOrder = false
            } else {
                return nil
            }
        }
        var score = total / Double(query.words.count)
        if isInOrder { score += 2 }
        if used.contains(0) { score += 3 }
        // Of two texts with the same words, the one that says little else is meant.
        score -= Double(min(words.count - used.count, 10)) * 0.5
        return FuzzyMatch(score: score, characters: characters)
    }

    private struct Fit {
        let score: Double
        let characters: Set<Int>
        let words: Range<Int>
    }

    private func best(for typed: Word, except used: Set<Int>) -> Fit? {
        let letters = typed.letters
        var best: Fit?
        func offer(_ score: Double, _ characters: Set<Int>, _ words: Range<Int>) {
            if score > best?.score ?? 0 {
                best = Fit(score: score, characters: characters, words: words)
            }
        }
        for (index, word) in words.enumerated() where !used.contains(index) {
            if let (score, places) = Self.fit(typed, in: word) {
                offer(score, Set(places.map { word.start + $0 }), index..<index + 1)
            }
            if let (characters, words) = joined(letters, from: index) {
                offer(80, characters, words)
            }
        }
        if used.isEmpty, (2...5).contains(letters.count),
            words.count >= letters.count,
            zip(words, letters).allSatisfy({ $0.letters[0] == $1 })
        {
            let initials = words.prefix(letters.count)
            offer(65, Set(initials.map(\.start)), 0..<letters.count)
        }
        return best
    }

    /// Words typed without the space between them, such as `newchat`.
    private func joined(
        _ letters: [Unicode.Scalar], from first: Int
    ) -> (Set<Int>, Range<Int>)? {
        guard letters.count > words[first].letters.count else { return nil }
        var characters: Set<Int> = []
        var rest = letters[...]
        for index in first..<words.count {
            let word = words[index]
            let count = min(rest.count, word.letters.count)
            guard rest.prefix(count).elementsEqual(word.letters.prefix(count)) else { return nil }
            characters.formUnion(word.start..<word.start + count)
            rest = rest.dropFirst(count)
            if rest.isEmpty { return (characters, first..<index + 1) }
        }
        return nil
    }

    /// The score, and which letters of `word` were meant.
    private static func fit(
        _ typedWord: Word, in wholeWord: Word
    ) -> (Double, any Sequence<Int>)? {
        let typed = typedWord.letters
        let word = wholeWord.letters
        let allowed = typed.count < 3 ? 0 : typed.count < 7 ? 1 : 2
        // Every letter that the word does not have is an error. This rules out most words.
        let missing = typedWord.missing(in: wholeWord)
        if missing > allowed { return nil }
        if typed == word { return (100, 0..<word.count) }
        if word.starts(with: typed) {
            return (92 - Double(min(word.count - typed.count, 10)) * 0.2, 0..<typed.count)
        }
        if typed.count >= 3, word.count > typed.count {
            for start in 1...word.count - typed.count
            where word[start..<start + typed.count].elementsEqual(typed) {
                return (70, start..<start + typed.count)
            }
        }
        if allowed > 0, let (errors, end) = typos(typed, in: word, allowed: allowed) {
            // Most people get the first letter right.
            let start = typed[0] == word[0] ? 62.0 : 52.0
            let isShort = typed.count == 3
            return (start - Double(errors) * 6 - (isShort ? 12 : 0), 0..<end)
        }
        return skipping(typed, in: word).map { (typed.count == 2 ? 38 : 45, $0) }
    }

    /// How many letters are wrong, missing, extra or swapped, and how much of the word was typed.
    private static func typos(
        _ typed: [Unicode.Scalar], in word: [Unicode.Scalar], allowed: Int
    ) -> (errors: Int, end: Int)? {
        guard word.count + allowed >= typed.count else { return nil }
        let word = word.prefix(typed.count + allowed)
        var twoBefore: [Int] = []
        var before = Array(0...word.count)
        for row in 1...typed.count {
            var line = [row] + Array(repeating: 0, count: word.count)
            for column in 1...word.count {
                let isSame = typed[row - 1] == word[column - 1]
                line[column] = min(
                    before[column] + 1, line[column - 1] + 1,
                    before[column - 1] + (isSame ? 0 : 1))
                if row > 1, column > 1, typed[row - 1] == word[column - 2],
                    typed[row - 2] == word[column - 1]
                {
                    line[column] = min(line[column], twoBefore[column - 2] + 1)
                }
            }
            if line.min()! > allowed { return nil }
            twoBefore = before
            before = line
        }
        let errors = before.min()!
        guard errors <= allowed else { return nil }
        // The longest of the best, so that a swap at the end is part of it.
        return (errors, before.lastIndex(of: errors)!)
    }

    /// The letters in their order with others left out, such as `prjct`.
    private static func skipping(
        _ typed: [Unicode.Scalar], in word: [Unicode.Scalar]
    ) -> [Int]? {
        // Two letters fit nearly every long word.
        let longest = typed.count == 2 ? 4 : typed.count * 3
        guard typed.count >= 2, typed[0] == word[0], word.count <= longest else { return nil }
        var places: [Int] = []
        for (index, letter) in word.enumerated() where places.count < typed.count {
            if letter == typed[places.count] { places.append(index) }
        }
        return places.count == typed.count ? places : nil
    }
}
