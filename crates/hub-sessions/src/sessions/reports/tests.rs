use super::*;

fn kept(texts: &[&str], limit: usize) -> Vec<String> {
    let mut said = texts
        .iter()
        .map(|text| Said {
            after: 0,
            text: text.to_string(),
        })
        .collect();
    keep_newest(&mut said, limit);
    said.into_iter().map(|said| said.text).collect()
}

#[test]
fn the_oldest_words_go_first() {
    assert_eq!(kept(&["one", "two", "six"], 9), ["one", "two", "six"]);
    assert_eq!(kept(&["one", "two", "six"], 8), ["two", "six"]);
    assert_eq!(kept(&["seven", "two", "six"], 7), ["two", "six"]);
    assert_eq!(kept(&["one", "two", "seven"], 5), ["seven"]);
}
