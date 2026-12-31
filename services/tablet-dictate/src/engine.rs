//! Turns a stream of sound into text, piece by piece.
//!
//! The model reads a window of a few seconds and knows nothing about what came before. Cutting the sound at every pause
//! would therefore give each piece a capital and a full stop of its own. So the window keeps the sound of the last
//! sentence until the next one has begun: only then is it clear that it was one. The model itself sees the words on both
//! sides of a pause and decides about punctuation there. Long pauses are shortened in the window, so thinking costs nothing.
//!
//! Who speaks without pauses or full stops gets a cut between two words when the window is full. The last words before the
//! cut stay in the window as context, and are left out of the text of the next piece.

/// Samples per second, and per step of the voice detection
pub const RATE: usize = 16000;
pub const BLOCK: usize = 512;

const fn blocks(ms: usize) -> usize {
    ms * RATE / 1000 / BLOCK
}

/// Silence that is kept before and after speech
const BEFORE: usize = blocks(480);
const AFTER: usize = blocks(400);
/// Silence after which the words so far are recognized
const PAUSE: usize = blocks(350);
/// The window is cut at this length
const WINDOW: usize = 14 * RATE;
/// While speech goes on, it is recognized for the display this often at most
const LIVE: usize = 2 * RATE;
/// Words that stay in the window as context after a cut within a sentence
const CONTEXT: usize = 3;

/// Words that have a capital only at the start of a sentence, or in a title after another capital, as in "Into The Wild"
const STARTS: [&str; 40] = [
    "A", "Also", "And", "Anyway", "At", "Because", "But", "By", "Can", "Did", "Do", "First", "He", "How", "If", "In", "It", "It's",
    "Maybe", "My", "No", "Now", "Oh", "Okay", "On", "She", "So", "That", "That's", "The", "Then", "There", "They", "This", "We",
    "What", "When", "Why", "Yes", "You",
];

const TITLES: [&str; 12] = ["A", "And", "At", "By", "First", "In", "It", "My", "No", "On", "The", "You"];

/// A piece of a word, as the model gives it, and when it begins, in seconds
pub struct Token {
    pub text: String,
    pub start: f32,
}

pub trait Model {
    fn recognize(&mut self, sound: &[f32]) -> Vec<Token>;
    /// Whether somebody speaks. Gets every block once, in order.
    fn is_speech(&mut self, block: &[f32]) -> bool;
}

#[derive(Clone, Debug, PartialEq)]
struct Word {
    text: String,
    start: usize,
    /// Start of its last token
    last: usize,
}

/// Text that does not change any more
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub text: String,
    pub mark: Mark,
}

/// Where to go on after a piece, also in another process
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    /// The sound before this sample is not needed any more
    pub from: u64,
    /// The words before this one are in the text already
    pub done: u64,
    /// How many words are between the two
    pub context: usize,
}

#[derive(Debug, Default, PartialEq)]
pub struct Output {
    pub pieces: Vec<Piece>,
    /// Words that may still change. Only given when they were looked at again.
    pub live: Option<String>,
}

pub struct Engine {
    sound: Vec<f32>,
    /// Pairs of a place in `sound` and its place in the recording, one after each cut
    places: Vec<(usize, u64)>,
    /// Blocks since the last speech
    silence: usize,
    /// There is speech in the window
    spoken: bool,
    /// Samples since speech was last recognized
    fresh: usize,
    /// Samples between two looks at speech that goes on
    live_every: usize,
    /// Place of the first word that is not in the text yet, and number of words before it
    done: usize,
    context: usize,
    words: Vec<Word>,
    /// The text so far ends with a sentence
    sentence_over: bool,
}

pub fn ends_sentence(word: &str) -> bool {
    let word = word.trim_end_matches(['"', '\'', ')', '”', '’']);
    if word.ends_with(['?', '!']) {
        return true;
    }
    let Some(stem) = word.strip_suffix('.') else {
        return false;
    };
    // "Mr.", "e.g." and "J." do not end one
    let known = ["Mr", "Mrs", "Ms", "Dr", "St", "vs", "etc", "Prof"];
    !(stem.contains('.') && !stem.contains(|c: char| c.is_ascii_digit())
        || known.contains(&stem)
        || stem.chars().count() == 1 && stem != "I" && stem.chars().all(char::is_alphabetic))
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

fn words(tokens: Vec<Token>) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    let mut space = true;
    for token in tokens {
        let start = (token.start.max(0.0) * RATE as f32) as usize;
        let text = token.text.replace('▁', " ");
        let part = text.trim();
        // The space may be a token of its own
        space |= text.starts_with(' ');
        if part.is_empty() {
            continue;
        }
        match words.last_mut() {
            Some(word) if !std::mem::take(&mut space) => {
                word.text.push_str(part);
                // A full stop is often reported long after the word
                if part.contains(char::is_alphanumeric) {
                    word.last = start;
                }
            }
            _ => {
                space = false;
                words.push(Word { text: part.to_string(), start, last: start });
            }
        }
    }
    // The small model hears a new sentence but often leaves out the full stop before it
    for next in 1..words.len() {
        let (before, word) = (&words[next - 1].text, words[next].text.trim_end_matches(','));
        let title = TITLES.contains(&word) && before.starts_with(char::is_uppercase);
        if STARTS.contains(&word) && before.ends_with(char::is_alphanumeric) && !title {
            words[next - 1].text.push('.');
        }
    }
    words
}

fn join(words: &[Word]) -> String {
    words.iter().map(|word| word.text.as_str()).collect::<Vec<_>>().join(" ")
}

impl Engine {
    /// The sound given to it has to begin at `mark.from`
    pub fn new(mark: Mark, sentence_over: bool) -> Self {
        Self {
            sound: Vec::new(),
            places: vec![(0, mark.from)],
            silence: 0,
            spoken: mark.context > 0,
            fresh: 0,
            live_every: LIVE,
            done: mark.done.saturating_sub(mark.from) as usize,
            context: mark.context,
            words: Vec::new(),
            sentence_over,
        }
    }

    /// Recognize speech that goes on less often than every so many seconds, on a slow processor
    pub fn set_live_every(&mut self, seconds: f32) {
        self.live_every = LIVE.max((seconds * RATE as f32) as usize);
    }

    fn place(&self, at: usize) -> u64 {
        let (from, place) = self.places.iter().rev().find(|(from, _)| *from <= at).unwrap_or(&self.places[0]);
        place + (at - from.min(&at)) as u64
    }

    fn remove(&mut self, from: usize, to: usize) {
        let place = self.place(to);
        self.sound.drain(from..to);
        self.places.retain(|(at, _)| *at < from || *at > to);
        for (at, _) in &mut self.places {
            if *at > to {
                *at -= to - from;
            }
        }
        self.places.push((from, place));
        self.places.sort_unstable();
        if from == 0 {
            self.places.retain(|(at, p)| *at > 0 || *p == place);
        }
    }

    /// One more block of sound. If `behind`, more is waiting already, and nothing is recognized just for the display.
    pub fn feed(&mut self, model: &mut impl Model, block: &[f32], behind: bool) -> Output {
        self.sound.extend_from_slice(block);
        if model.is_speech(block) {
            self.silence = 0;
            self.spoken = true;
            self.fresh += block.len();
        } else {
            self.silence += 1;
            if !self.spoken {
                let keep = BEFORE * BLOCK;
                if self.sound.len() > keep {
                    self.remove(0, self.sound.len() - keep);
                    self.done = 0;
                }
                return Output::default();
            }
            if self.silence > BEFORE + AFTER {
                let from = self.sound.len() - (BEFORE + 1) * BLOCK;
                self.remove(from, from + BLOCK);
            }
        }
        let full = self.sound.len() >= WINDOW;
        // The first words soon, so that it is clear that it listens
        let every = if self.words.is_empty() { RATE } else { self.live_every };
        let due = self.fresh > 0 && (self.silence == PAUSE || self.silence == 0 && self.fresh >= every);
        if full && self.fresh > 0 || due && !behind { self.look(model, full) } else { Output::default() }
    }

    /// The recording is over: the rest of the text
    pub fn finish(&mut self, model: &mut impl Model) -> Output {
        if self.fresh > 0 {
            self.recognize(model);
        }
        let mut output = Output { pieces: vec![], live: Some(String::new()) };
        let (count, end) = (self.words.len(), self.sound.len());
        let place = self.place(end);
        if count > 0 {
            let mut piece = self.take(count);
            piece.mark = Mark { from: place, done: place, context: 0 };
            output.pieces.push(piece);
        }
        self.remove(0, end);
        (self.done, self.context, self.spoken) = (0, 0, false);
        output
    }

    fn recognize(&mut self, model: &mut impl Model) {
        self.fresh = 0;
        let mut words = words(model.recognize(&self.sound));
        words.drain(..self.known(&words));
        self.words = words;
    }

    /// How many of the first words are in the text already. The model may hear the context a little differently than
    /// before and place words a little earlier or later, so take the best match of both, number and time.
    fn known(&self, words: &[Word]) -> usize {
        if self.context == 0 {
            return 0;
        }
        let cost = |count: usize| {
            let start = words.get(count).map_or(self.sound.len(), |word| word.start);
            // The gap before the first new word belongs to it
            let end = count.checked_sub(1).map_or(0, |last| words[last].last);
            let late = self.done.saturating_sub(start) as f32;
            let early = (end + RATE / 25).saturating_sub(self.done) as f32;
            (late + early) / RATE as f32 * 4.0 + count.abs_diff(self.context) as f32 * 0.25
        };
        (0..=words.len().min(self.context + 4)).min_by(|a, b| cost(*a).total_cmp(&cost(*b))).unwrap_or(0)
    }

    /// The first words as text, which follows on what there is
    fn take(&mut self, count: usize) -> Piece {
        let mut taken: Vec<Word> = self.words.drain(..count).collect();
        if self.sentence_over && let Some(first) = taken.first_mut() {
            first.text = capital(&first.text);
        }
        self.sentence_over = taken.last().is_some_and(|word| ends_sentence(&word.text));
        Piece { text: join(&taken), mark: Mark::default() }
    }

    fn look(&mut self, model: &mut impl Model, full: bool) -> Output {
        self.recognize(model);
        let mut output = Output::default();
        if let Some(count) = self.complete(full) {
            output.pieces.push(self.cut(count));
        } else if self.words.is_empty() && full {
            // Something that is no speech
            let end = self.sound.len().saturating_sub(BEFORE * BLOCK);
            self.remove(0, end);
            (self.done, self.context, self.spoken) = (0, 0, self.silence == 0);
        }
        output.live = Some(join(&self.words));
        output
    }

    /// Number of words that can be typed now
    fn complete(&self, full: bool) -> Option<usize> {
        let words = &self.words;
        let end = self.sound.len();
        // The next sentence has begun clearly, so this one does not change any more
        let sentence = (1..words.len()).rev().find(|&next| {
            ends_sentence(&words[next - 1].text)
                && (words.len() - next >= 3 || words.len() - next >= 2 && self.silence >= PAUSE)
                && end.saturating_sub(words[next].start) >= RATE * 6 / 10
        });
        if sentence.is_some() || !full {
            return sentence;
        }
        // The longest gap between two words in the later half, but not right at the end, where words still change
        let gap = |next: &usize| words[*next].start - words[*next - 1].last.min(words[*next].start);
        (1..words.len())
            .filter(|&next| (end * 2 / 5..end - RATE * 2).contains(&words[next].start))
            .max_by_key(gap)
            .or((words.len() > 1).then(|| words.len() / 2))
    }

    /// Take so many words out of the window
    fn cut(&mut self, count: usize) -> Piece {
        let (before, next) = (self.words[count - 1].last, self.words[count].start);
        // The model gives the start of the last token. The quietest place after it is where the word is over.
        let step = RATE / 100;
        let level = |at: usize| {
            let part = &self.sound[at.saturating_sub(step)..(at + step).min(self.sound.len())];
            part.iter().map(|s| s * s).sum::<f32>() / part.len().max(1) as f32
        };
        let pause = next.saturating_sub(before) > RATE * 45 / 100;
        let (from, done, context);
        if pause && ends_sentence(&self.words[count - 1].text) {
            // Later is better when it is equally quiet, but the first sound of a word is quiet too
            let to = next.saturating_sub(RATE * 8 / 100);
            let quiet = (before + RATE / 10..=to).step_by(step).min_by(|a, b| level(*a).total_cmp(&level(*b)));
            (from, done, context) = (quiet.unwrap_or(to), 0, 0);
        } else {
            let first = count.saturating_sub(CONTEXT);
            from = self.words[first].start.saturating_sub(RATE / 10).min(next);
            (done, context) = (next - from, count - first);
        }
        let mut piece = self.take(count);
        piece.mark = Mark { from: self.place(from), done: self.place(from + done), context };
        self.remove(0, from);
        for word in &mut self.words {
            word.start = word.start.saturating_sub(from);
            word.last = word.last.saturating_sub(from);
        }
        (self.done, self.context) = (done, context);
        piece
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Speech is a level of n/1000 for word n of the script, silence is 0. Every word lasts 0.3 s with 0.05 s after it.
    struct Fake {
        script: Vec<&'static str>,
        calls: usize,
        longest: usize,
    }

    impl Model for Fake {
        fn is_speech(&mut self, block: &[f32]) -> bool {
            block.iter().any(|s| *s > 0.0)
        }
        fn recognize(&mut self, sound: &[f32]) -> Vec<Token> {
            self.calls += 1;
            self.longest = self.longest.max(sound.len());
            let mut tokens = Vec::new();
            let (mut last, mut run) = (0, 0);
            for (at, s) in sound.iter().enumerate() {
                let word = (s * 1000.0).round() as usize;
                run = if word == last { run + 1 } else { 0 };
                // Half a word is not recognized
                if word > 0 && run == 2000 {
                    tokens.push(Token { text: format!(" {}", self.script[word - 1]), start: (at - 1900) as f32 / RATE as f32 });
                }
                last = word;
            }
            if let Some(first) = tokens.first_mut() {
                first.text = format!(" {}", capital(first.text.trim()));
            }
            tokens
        }
    }

    fn speak(script: &str) -> (Vec<&'static str>, Vec<f32>) {
        let (mut words, mut sound) = (Vec::new(), vec![0.0; RATE]);
        for word in script.split_whitespace() {
            if let Some(pause) = word.strip_prefix('_') {
                sound.resize(sound.len() + pause.parse::<usize>().unwrap() * RATE / 1000, 0.0);
                continue;
            }
            words.push(&*word.to_string().leak());
            sound.resize(sound.len() + 4800, words.len() as f32 / 1000.0);
            sound.resize(sound.len() + 800, 0.0);
        }
        (words, sound)
    }

    fn run(script: &str, behind: bool, restart: bool) -> (Vec<Piece>, Fake) {
        let (script, sound) = speak(script);
        let mut model = Fake { script, calls: 0, longest: 0 };
        let mut engine = Engine::new(Mark::default(), true);
        let mut pieces = Vec::new();
        let mut at = 0;
        while at < sound.len() {
            let mut block = sound[at..(at + BLOCK).min(sound.len())].to_vec();
            block.resize(BLOCK, 0.0);
            at += BLOCK;
            let new = engine.feed(&mut model, &block, behind).pieces;
            assert!(engine.sound.len() <= WINDOW + RATE, "{}", engine.sound.len());
            if restart && let Some(piece) = new.last() {
                // As after a crash of the process right after the piece
                engine = Engine::new(piece.mark, ends_sentence(&piece.text));
                at = piece.mark.from as usize;
            }
            pieces.extend(new);
        }
        pieces.extend(engine.finish(&mut model).pieces);
        (pieces, model)
    }

    fn text(pieces: &[Piece]) -> String {
        pieces.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join(" ")
    }

    fn check(script: &str) -> Vec<Piece> {
        let want = script.split_whitespace().filter(|w| !w.starts_with('_')).collect::<Vec<_>>().join(" ");
        for (behind, restart) in [(false, false), (true, false), (false, true), (true, true)] {
            let (pieces, model) = run(script, behind, restart);
            assert_eq!(text(&pieces), want, "behind {behind}, restart {restart}");
            assert!(model.longest <= WINDOW + BLOCK);
        }
        run(script, false, false).0
    }

    #[test]
    fn words_from_tokens() {
        let tokens = |parts: &[&str]| parts.iter().map(|part| Token { text: part.to_string(), start: 0.0 }).collect();
        assert_eq!(join(&words(tokens(&["▁the", " ", "ed", "ge", " so", "on"]))), "the edge soon");
        assert_eq!(join(&words(tokens(&[" the", " train", " The", " bus", ".", " But", " no"]))), "the train. The bus. But no");
        assert_eq!(join(&words(tokens(&[" Into", " The", " Wild", " Tuesday", " But"]))), "Into The Wild Tuesday. But");
    }

    #[test]
    fn a_pause_does_not_end_a_sentence() {
        let pieces = check("I think _3000 that we _9000 should go. _700 Then we eat now and we drink _500 and we sleep.");
        assert_eq!(pieces[0].text, "I think that we should go.");
        assert_eq!(pieces.len(), 2);
    }

    #[test]
    fn sentences_without_a_pause() {
        check("One two three. Four five six. Seven eight nine. Ten eleven twelve. Now it goes on and on.");
    }

    #[test]
    fn nobody_pauses_or_ends_a_sentence() {
        let script = (0..400).map(|n| format!("{}{n}", if n == 0 { "W" } else { "w" })).collect::<Vec<_>>().join(" ");
        assert!(check(&script).len() > 8);
    }

    #[test]
    fn long_and_mixed() {
        let mut script = String::new();
        for n in 0..90 {
            script += &format!("S{n} is one _{} sentence with {}. _{} ", n * 37 % 900, "more ".repeat(n % 9), n * 91 % 2500);
        }
        let script = script.replace(" .", ".");
        check(&script);
    }

    #[test]
    fn silence_costs_nothing() {
        let (pieces, model) = run("_60000 Yes. _600000", false, false);
        assert_eq!(text(&pieces), "Yes.");
        assert_eq!(model.calls, 1);
        let (pieces, model) = run("_60000", false, false);
        assert_eq!((pieces.len(), model.calls), (0, 0));
    }

    #[test]
    fn ends() {
        assert!(ends_sentence("go.") && ends_sentence("what?\"") && ends_sentence("I.") && ends_sentence("3.5."));
        assert!(!ends_sentence("Mr.") && !ends_sentence("e.g.") && !ends_sentence("go,") && !ends_sentence("J."));
    }
}
