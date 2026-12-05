# Readable letter samples (public specification §25.6)

Written once by `write_readable_samples` in `crates/formats/src/readable.rs` (rule R7: never written again). Anyone
writing their own checker can test against them; `expected.json` says what each must give.

| File | What it is | Check (§25.4) |
|---|---|---|
| `letter.odletter` | The signed letter the PDFs carry (§13.3, `to` empty, one page with `kept`) | — |
| `good.pdf` | A one-page PDF with the letter embedded as an incremental update (cross-reference table) | passes; check number `KST7-72Z6-2Y9D` |
| `pages-changed.pdf` | `good.pdf` with the total people read changed to `0128.00` in the page | passes, and shows `1280.00`: the page is not what is checked (§25.5) |
| `compact.pdf` | As another program saves it: catalog and file specification in a compressed object stream, a cross-reference stream, the letter `/FlateDecode`d | passes; same check number |
| `no-letter.pdf` | The same page with nothing embedded (as a screenshot saved as PDF would be) | `noLetter` |

The letter is signed by the test identity of `crate::seal::tests::sealer(1, 2, …)` (named "Zhang"; not a real person).
