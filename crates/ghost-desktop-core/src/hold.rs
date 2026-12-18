//! Ghost Desktop's pause (ADR 0082 as amended 2026-12-17, §"Stop, pause and
//! the microphone"): "stop listening", "hang on", "give me a minute" and the
//! like put Ghost on hold with the microphone on only to hear the person come
//! back; the name said deliberately, "Ghost, I'm back", or a plain request to
//! resume brings it back.
//!
//! Both decisions are local, and they have to be: while paused nothing heard
//! may leave the machine, so the resume test cannot ask a provider, and the
//! pause itself is caught before any provider is asked about the words (a hold
//! utterance and the words after it stay local). This is the local rule the
//! amendment allows where the decision engine is not there. It is small on
//! purpose and measured (`docs/benchmarks/2026-12-17-always-know.md`):
//! the whole utterance must be the request, so a request that merely mentions
//! waiting or the name goes on to the decision as before.
//!
//! The rule works on the recogniser's words as they come. The name said on
//! its own ("Ghost.", "Hey Ghost."), the wake phrase opening an utterance
//! ("Hey Ghost, ..."), or the name with a request to resume ("Ghost, I'm
//! back") resumes; the name with anything else ("Ghost, that was wrong",
//! "ghost stories are fun") stays on hold, and so does a name-like word
//! ("Go home.") unless a resume request follows it ("Go, I'm back.").

/// Leading words that change nothing: politeness, fillers and acknowledgements.
const LEADING: &[&str] = &[
    "ok", "okay", "alright", "right", "so", "um", "uh", "er", "hmm", "please", "sorry", "oh",
    "well", "actually", "and", "yeah", "yes", "hey", "now", "all",
];
/// Trailing words that change nothing.
const TRAILING: &[&str] = &[
    "please", "thanks", "thank", "you", "now", "ok", "okay", "then", "there",
];
/// How long a pause asks for: any of these may follow a pause verb.
const WHILE: &[&str] = &[
    "a", "one", "sec", "second", "seconds", "secs", "minute", "minutes", "moment", "bit", "few",
    "little", "while", "for", "now", "just", "two", "couple", "of", "mins", "min",
];
/// What the pause is about: may follow a pause verb ("hang on a sec, I need
/// to take this call").
const ABOUT: &[&str] = &[
    "i",
    "need",
    "to",
    "take",
    "this",
    "that",
    "call",
    "have",
    "got",
    "gotta",
    "m",
    "am",
    "on",
    "a",
    "the",
    "phone",
    "someone",
    "s",
    "here",
    "at",
    "door",
    "talking",
    "talk",
    "with",
    "somebody",
    "while",
    "listening",
    "commands",
    "taking",
    "me",
    "for",
    "now",
    "ghost",
    "your",
    "mic",
    "microphone",
];

/// How the recogniser bends the name ("Go stop listening"): counted as the
/// name only before a pause or a resume request.
const BENT: &[&str] = &["go", "ghosts", "goes", "host", "most", "post"];

/// The words that make a following clause a reason to pause.
const REASON: &[&str] = &[
    "call",
    "phone",
    "door",
    "someone",
    "somebody",
    "talking",
    "talk",
    "listening",
    "commands",
    "mic",
    "microphone",
    "here",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .replace(['\u{2019}', '\''], " ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

fn trim(mut w: &[String], name: bool) -> &[String] {
    loop {
        match w {
            [first, rest @ ..] if LEADING.contains(&first.as_str()) || name && first == "ghost" => {
                w = rest;
            }
            [rest @ .., last] if TRAILING.contains(&last.as_str()) || name && last == "ghost" => {
                w = rest;
            }
            _ => return w,
        }
    }
}

/// The verbs of a pause, each as the words it begins with.
fn pause_verb(w: &[String]) -> Option<usize> {
    let s: Vec<&str> = w.iter().map(String::as_str).collect();
    let starts = |p: &[&str]| s.len() >= p.len() && s[..p.len()] == *p;
    for p in [
        &["stop", "listening"][..],
        &["pause", "listening"],
        &["pause", "commands"],
        &["pause"],
        &["hang", "on"],
        &["hold", "on"],
        &["hold", "up"],
        &["give", "me"],
        &["wait", "a"],
        &["one", "sec"],
        &["one", "second"],
        &["one", "moment"],
        &["one", "minute"],
        &["just", "a"],
        &["take", "a", "break"],
        &["stop", "taking", "commands"],
        &["don", "t", "listen"],
        &["do", "not", "listen"],
        &["ignore", "me"],
        &["go", "on", "hold"],
        &["be", "right", "back"],
        &["brb"],
    ] {
        if starts(p) {
            return Some(p.len());
        }
    }
    None
}

/// The whole utterance asks Ghost to pause: a pause verb, then at most how
/// long and what for. Normalized words (punctuation removed) or raw both work.
pub fn pauses(text: &str) -> bool {
    let w = words(text);
    let mut w = trim(&w, true);
    // The recogniser's bent name before a pause ("Go stop listening").
    if let [first, rest @ ..] = w
        && BENT.contains(&first.as_str())
        && pause_verb(rest).is_some()
    {
        w = rest;
    }
    let Some(n) = pause_verb(w) else {
        return false;
    };
    let rest = &w[n..];
    // "Give me a minute" needs its duration; "give me the file" is a request.
    if w[0] == "give" && !rest.iter().any(|x| WHILE.contains(&x.as_str()) && x != "a") {
        return false;
    }
    if w[0] == "wait" || w[0] == "just" {
        // "Wait a minute", "just a sec": a duration, nothing else.
        return rest.iter().all(|x| WHILE.contains(&x.as_str()))
            && rest.iter().any(|x| x != "a" && x != "just");
    }
    if rest.iter().all(|x| WHILE.contains(&x.as_str())) {
        return true;
    }
    // A reason may follow ("I need to take this call"), but only one that
    // names why Ghost should stop listening: "hold on to this" is a request.
    rest.len() <= 12
        && rest
            .iter()
            .all(|x| WHILE.contains(&x.as_str()) || ABOUT.contains(&x.as_str()))
        && rest.iter().any(|x| REASON.contains(&x.as_str()))
}

/// Words that ask to resume, after the name and fillers are set aside.
fn resume_request(w: &[String]) -> bool {
    let s: Vec<&str> = w.iter().map(String::as_str).collect();
    matches!(
        s.as_slice(),
        ["i", "m", "back"]
            | ["im", "back"]
            | ["i", "am", "back"]
            | ["we", "re", "back"]
            | ["were", "back"]
            | ["we", "are", "back"]
            | ["back"]
            | ["back", "to", "work"]
            | ["resume"]
            | ["resume", "listening"]
            | ["resume", "commands"]
            | ["unpause"]
            | ["un", "pause"]
            | ["start", "listening"]
            | ["start", "listening", "again"]
            | ["listen", "again"]
            | ["you", "can", "listen"]
            | ["you", "can", "listen", "again"]
            | ["you", "can", "listen", "now"]
            | ["continue", "listening"]
            | ["keep", "listening"]
            | ["come", "back"]
            | ["wake", "up"]
            | ["i", "m", "ready"]
            | ["let", "s", "continue"]
            | ["let", "s", "go", "on"]
            | ["let", "s", "get", "back", "to", "it"]
    )
}

/// A plain request to resume needs no name: it says resume, or listen.
fn plain_resume(w: &[String]) -> bool {
    let s: Vec<&str> = w.iter().map(String::as_str).collect();
    matches!(
        s.as_slice(),
        ["resume"]
            | ["resume", "listening"]
            | ["resume", "commands"]
            | ["unpause"]
            | ["un", "pause"]
            | ["start", "listening"]
            | ["start", "listening", "again"]
            | ["you", "can", "listen", "again"]
            | ["you", "can", "listen", "now"]
            | ["continue", "listening"]
    )
}

/// Only the name, with "hey" or "okay" before it at most ("Ghost.", "Hey
/// Ghost."). The recogniser ends a segment at a pause, so "Ghost, read me the
/// letter" can arrive as "Ghost," and then the rest: a bare name resumes only
/// when silence follows it (`BARE_QUIET`), which the listen loop checks.
pub fn bare_name(raw: &str) -> bool {
    let all = words(raw);
    let mut i = 0;
    while i < all.len() && matches!(all[i].as_str(), "hey" | "ok" | "okay" | "oh" | "hi") {
        i += 1;
    }
    i + 1 == all.len() && all[i] == "ghost"
}

/// How long a bare name must be followed by silence to count as deliberate.
pub const BARE_QUIET: std::time::Duration = std::time::Duration::from_millis(900);

/// While paused: does this utterance bring Ghost back? Raw recogniser words,
/// punctuation kept.
pub fn resumes(raw: &str) -> bool {
    let lower = raw.trim().to_lowercase();
    let all = words(&lower);
    if all.is_empty() {
        return false;
    }
    // Where the name is, if the utterance opens with it (after hey/ok).
    let mut i = 0;
    while i < all.len() && matches!(all[i].as_str(), "hey" | "ok" | "okay" | "oh" | "hi") {
        i += 1;
    }
    let opener = i > 0;
    let named = all.get(i).is_some_and(|w| w == "ghost");
    if named {
        let rest = &all[i + 1..];
        // "Ghost." / "Hey Ghost" alone, or "Hey Ghost ..." (the wake phrase,
        // as ordinary Ghost's hold takes it).
        if rest.is_empty() || opener {
            return true;
        }
        // "Ghost, I'm back". The name with anything else ("Ghost, that was
        // wrong", "Ghost stories") stays on hold: a resume is asked for.
        return resume_request(trim(rest, true));
    }
    // A name the recogniser bent ("Go, I'm back", "Ghosts, resume") counts
    // only with a request to resume after it.
    if let Some(first) = all.get(i)
        && BENT.contains(&first.as_str())
        && resume_request(trim(&all[i + 1..], true))
    {
        return true;
    }
    let core = trim(&all, true);
    plain_resume(core) || resume_request(core) && all.iter().any(|w| w == "ghost")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What pauses and what does not, as the recogniser writes it.
    #[test]
    fn a_pause_is_the_whole_utterance() {
        for (said, pause) in [
            ("Stop listening.", true),
            ("Ghost, stop listening.", true),
            ("Go stop listening.", true),
            ("Go pause the video.", false),
            ("Stop listening for now.", true),
            ("Hang on.", true),
            ("Hang on a sec.", true),
            ("Hang on, Ghost.", true),
            ("Hold on a minute.", true),
            ("Give me a minute.", true),
            ("Give me a few minutes.", true),
            ("Give me a second, I need to take this call.", true),
            ("Pause.", true),
            ("Pause commands.", true),
            ("Ghost, pause.", true),
            ("Okay, one sec.", true),
            ("Just a moment.", true),
            ("Wait a minute.", true),
            ("Take a break.", true),
            ("I'll be right back.", false),
            ("Be right back.", true),
            ("Don't listen for a bit.", true),
            // Requests that mention waiting, and ordinary words.
            ("Give me the file.", false),
            ("Pause the video.", false),
            ("Hang on to that draft and send it later.", false),
            ("Wait.", false),
            ("Open the browser.", false),
            ("Turn the microphone off.", false),
            ("Stop.", false),
            ("Stop reading.", false),
            ("Hold on to this.", false),
            ("Just a test.", false),
        ] {
            assert_eq!(pauses(said), pause, "{said:?}");
        }
    }

    #[test]
    fn a_bare_name_is_only_the_name() {
        for (said, bare) in [
            ("Ghost.", true),
            ("Ghost,", true),
            ("Hey Ghost.", true),
            ("Okay Ghost?", true),
            ("Ghost, I'm back.", false),
            ("Ghost stories.", false),
            ("Hey.", false),
        ] {
            assert_eq!(bare_name(said), bare, "{said:?}");
        }
    }

    #[test]
    fn the_name_said_deliberately_or_a_plain_request_resumes() {
        for (said, back) in [
            ("Ghost, I'm back.", true),
            ("Ghost I'm back.", true),
            ("Ghost were back.", true),
            ("Ghost.", true),
            ("Hey Ghost.", true),
            ("Hey Ghost, open the browser.", true),
            ("Ghost, open the browser.", false),
            ("Ghost, that was wrong.", false),
            ("OK Ghost, let's continue.", true),
            ("Resume listening.", true),
            ("Start listening again.", true),
            ("Unpause.", true),
            ("Go, I'm back.", true),
            ("I'm back, Ghost.", true),
            // Talk that must not resume.
            ("I'm back.", false),
            ("Sorry, I'm back, where were we?", false),
            ("Ghost stories are my favorite.", false),
            ("The ghost in the machine.", false),
            ("We should ghost them.", false),
            ("Go home.", false),
            ("Go ahead and continue.", false),
            ("Let's continue.", false),
            ("Continue.", false),
            ("Can you hear me?", false),
            ("Open the browser.", false),
            ("", false),
        ] {
            assert_eq!(resumes(said), back, "{said:?}");
        }
    }
}
