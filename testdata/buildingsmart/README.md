# IDS files of buildingSMART

The public IDS (Information Delivery Specification) files of buildingSMART International,
copied unchanged. `crates/ifcnext-validate/tests/buildingsmart.rs` runs ifcnext on every one.

| Folder | What it holds | From | Licence |
|---|---|---|---|
| `ids/Tests` | The conformance suite: 334 pairs of an IDS and a model. The start of a file name is the expected result (`pass`, `fail`, `invalid`) | [buildingSMART/IDS](https://github.com/buildingSMART/IDS) at `600ff43819c98de7d5e7a541f63eee65929a18c4` (2026-12-23) | [CC BY-SA 4.0](ids/LICENSES/CC-BY-SA-4.0.txt), see [LICENSE.md](ids/LICENSE.md) |
| `ids/Examples` | 12 example IDS files and one model | The same commit | CC BY-SA 4.0 |
| `ids-audit-tool` | 80 IDS files the official audit tool is tested with: valid files, invalid files, files from its issues | [buildingSMART/IDS-Audit-tool](https://github.com/buildingSMART/IDS-Audit-tool) at `4aee20d55cc329d785bf2c21abb2707902ff1a3d` (2026-12-10), folder `testing.shared` | [MIT](ids-audit-tool/LICENSE) |

Copyright buildingSMART International Limited. These files keep their own licences: they are
test data only, not part of ifcnext, and no package or binary contains them. The schema and the
documentation of the standard are not copied (CC BY-ND 4.0).

To update: copy the folders again from a newer commit, change the commits above and run
`cargo test -p ifcnext-validate --test buildingsmart`.
