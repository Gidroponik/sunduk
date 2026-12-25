//! Name order as Explorer shows it: case does not matter and `file2` comes before `file10`.

use std::cmp::Ordering;
use std::iter::Peekable;
use std::str::Chars;

pub fn compare(a: &str, b: &str) -> Ordering {
    let (mut left, mut right) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let (Some(&x), Some(&y)) = (left.peek(), right.peek()) else {
            // One name is over: the shorter one goes first, equal ones keep a stable order.
            return left.peek().is_some().cmp(&right.peek().is_some()).then_with(|| a.cmp(b));
        };
        let order = if x.is_ascii_digit() && y.is_ascii_digit() {
            compare_numbers(&mut left, &mut right)
        } else {
            left.next();
            right.next();
            if x == y { Ordering::Equal } else { x.to_lowercase().cmp(y.to_lowercase()) }
        };
        if order.is_ne() {
            return order;
        }
    }
}

/// Compares two runs of digits of any length by value.
fn compare_numbers(left: &mut Peekable<Chars>, right: &mut Peekable<Chars>) -> Ordering {
    while left.next_if_eq(&'0').is_some() {}
    while right.next_if_eq(&'0').is_some() {}
    let mut first_difference = Ordering::Equal;
    loop {
        let x = left.next_if(char::is_ascii_digit);
        let y = right.next_if(char::is_ascii_digit);
        match (x, y) {
            (Some(x), Some(y)) => first_difference = first_difference.then(x.cmp(&y)),
            (None, None) => return first_difference,
            // More digits left means a bigger number.
            (x, y) => return x.is_some().cmp(&y.is_some()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_case() {
        let mut names = vec!["file10", "File2", "file1", "Яма", "арбуз", "file02b", "a", ""];
        names.sort_by(|a, b| compare(a, b));
        assert_eq!(names, ["", "a", "file1", "File2", "file02b", "file10", "арбуз", "Яма"]);
        assert_eq!(compare("9999999999999999999999998", "9999999999999999999999999"), Ordering::Less);
        assert_eq!(compare("a", "a"), Ordering::Equal);
        assert_ne!(compare("a01", "a1"), Ordering::Equal);
    }
}
