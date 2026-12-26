# Examples

| Example | What it shows |
|---|---|
| [`web-viewer`](web-viewer/) | Open and render an `.ifc` in the browser with WebAssembly and three.js, with no server and no conversion. Includes picking, a properties panel and hiding by type |
| [`web-embed`](web-embed/) | The viewer on any page with one `<script>` tag from a CDN, like jQuery: a viewer opened by an attribute, and one driven by the page with the console commands (`ifc.find`, `ifc.select`, ...). How to deploy it |
| [`validate`](validate/) | Validate a model against an IDS file (buildingSMART) and a Revit health rule set, from the Python SDK (`validate.py`) or the CLI (`validate-cli.ps1`, `validate-cli.sh`), with an HTML, JSON and CSV report |

[`sample/use-cases`](../sample/use-cases/) answers 100 questions from forums and GitHub issues with short Python scripts.

Each language SDK also has a short `example.*` under [`bindings/`](../bindings/).
