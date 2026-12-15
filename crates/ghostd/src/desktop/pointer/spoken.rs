use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Button {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    pub(super) fn vector(self) -> [i32; 2] {
        match self {
            Self::Up => [0, -1],
            Self::Down => [0, 1],
            Self::Left => [-1, 0],
            Self::Right => [1, 0],
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum Command {
    Grid,
    ZoomHere,
    Back,
    Cell(u8),
    Landmark(u8),
    Nudge(Direction),
    Click(Button),
    DoubleClick,
    Scroll(Direction),
    DragFrom,
    DragTo,
    Where,
    Dwell,
    Cancel,
}

fn number(word: &str) -> Option<u8> {
    let n = match word {
        "one" => 1,
        "two" => 2,
        "three" => 3,
        "four" => 4,
        "five" => 5,
        "six" => 6,
        "seven" => 7,
        "eight" => 8,
        "nine" => 9,
        _ => word.parse().ok()?,
    };
    (1..=9).contains(&n).then_some(n)
}

/// Parse only addressed local operator speech, after stripping the wake name.
pub fn parse(words: &str) -> Option<Command> {
    use Command::*;
    if words.len() > 96 {
        return None;
    }
    let lower = words
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase();
    let direct = match lower.as_str() {
        "show grid" | "pointer grid" => Grid,
        "zoom here" => ZoomHere,
        "zoom out" | "grid back" => Back,
        "click" | "left click" => Click(Button::Left),
        "right click" => Click(Button::Right),
        "double click" => DoubleClick,
        "drag from here" | "drag from here to there" => DragFrom,
        "drag to here" | "drag to there" | "drop here" => DragTo,
        "where is the pointer" | "where's the pointer" | "where s the pointer" => Where,
        "dwell here" => Dwell,
        "stop" | "cancel pointer" | "cancel drag" | "cancel grid" => Cancel,
        _ => {
            let (verb, argument) = lower.split_once(' ')?;
            match verb {
                "cell" | "grid" => return number(argument).map(Cell),
                "landmark" => return number(argument).map(Landmark),
                _ => {}
            }
            let direction = match argument {
                "up" => Direction::Up,
                "down" => Direction::Down,
                "left" => Direction::Left,
                "right" => Direction::Right,
                _ => return None,
            };
            match verb {
                "nudge" => Nudge(direction),
                "scroll" => Scroll(direction),
                _ => return None,
            }
        }
    };
    Some(direct)
}
