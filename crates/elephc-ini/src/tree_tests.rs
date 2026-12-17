//! Purpose:
//! Unit tests of the result tree against what `php -n` builds from the same text.

use crate::{build_tree, symtable_key, Event, Key, Node, Session, Value, MODE_NORMAL};

fn events(input: &str) -> Vec<Event> {
    let mut session = Session::open(input.as_bytes(), MODE_NORMAL, None);
    session.finish();
    session.events().to_vec()
}

fn tree_of(input: &str, sections: bool) -> Vec<(Key, Node)> {
    build_tree(&events(input), sections)
}

fn key(text: &str) -> Key {
    symtable_key(text.as_bytes())
}

fn node(text: &str) -> Node {
    Node::Value(Value::Str(text.as_bytes().to_vec()))
}

#[test]
fn repeats_replace_in_place_and_offsets_append() {
    let tree = tree_of("a = 1\nb = 2\na = 3\nl[] = x\nl[] = y\nl[k] = z\n7 = q\n", false);
    assert_eq!(tree[0], (key("a"), node("3")));
    assert_eq!(tree[1], (key("b"), node("2")));
    assert_eq!(
        tree[2],
        (
            key("l"),
            Node::Array(vec![
                (Key::Int(0), node("x")),
                (Key::Int(1), node("y")),
                (key("k"), node("z")),
            ])
        )
    );
    assert_eq!(tree[3], (Key::Int(7), node("q")));
}

#[test]
fn an_offset_after_a_plain_entry_resets_it_to_an_array() {
    let tree = tree_of("a = 1\na[] = 2\n", false);
    assert_eq!(tree, vec![(key("a"), Node::Array(vec![(Key::Int(0), node("2"))]))]);
}

#[test]
fn entries_file_under_their_section_only_when_asked() {
    let source = "top = 1\n[s]\na = 2\n[s]\nb = 3\n";
    assert_eq!(
        tree_of(source, false),
        vec![(key("top"), node("1")), (key("a"), node("2")), (key("b"), node("3"))]
    );
    assert_eq!(
        tree_of(source, true),
        vec![
            (key("top"), node("1")),
            (key("s"), Node::Array(vec![(key("b"), node("3"))])),
        ]
    );
}

#[test]
fn keys_follow_the_symbol_table_rule() {
    assert_eq!(key("5"), Key::Int(5));
    assert_eq!(key("-5"), Key::Int(-5));
    assert_eq!(key("05"), Key::Str(b"05".to_vec()));
    assert_eq!(key("-0"), Key::Str(b"-0".to_vec()));
    assert_eq!(key("0"), Key::Int(0));
    assert_eq!(key("9223372036854775808"), Key::Str(b"9223372036854775808".to_vec()));
}
