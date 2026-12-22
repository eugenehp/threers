# threers-spell

Spellcheck and autocorrect for text typed into an app, in pure Rust and
ready for WebAssembly. Part of [threers](https://threers.dev), and usable on
its own.

```rust
use threers_spell::Speller;

let mut s = Speller::new(true); // with the English word list
assert!(s.is_correct("walked") && !s.is_correct("teh"));
assert_eq!(s.autocorrect("teh").as_deref(), Some("the"));
s.add_word("kubectl", 3.0); // a word of the app's own, and how much it counts
assert!(s.is_correct("kubectl"));
let fixes = s.suggestions("tge", 3); // ranked, best first
```

## Where the words come from

Up to three places, each switched on or off by the app:

- **English:** Webster's Second International (public domain) with its
  inflections understood ("walked", "computers" and "happier" are words
  because "walk", "computer" and "happy" are), plus everyday words newer than
  it.
- **The app's own words**, each with a weight: what the user has typed before
  (`add_word`, `add_words_in`).
- **The words on screen now** (`set_screen`).

A word it does not know gets fixes within two edits, ranked as a phone
keyboard ranks them: a swapped pair ("teh") or a neighbouring key ("tge")
costs less than any other slip, and a common word, or one the user types
often, wins a tie. `autocorrect` returns the fix to make on space, when one
is sure enough. The crate also has word segmentation and hyphenation.

## Examples

```sh
cargo run --release --example check_text -- notes.txt   # what autocorrect would change in a text
```

## License

MIT. See the [threers repository](https://github.com/eugenehp/threers).
