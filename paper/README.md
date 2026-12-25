# Research article

**IFC Next: Out-of-Core Indexing and Parallel Geometry for Large Building Information Models**, by Chuong Ho.

Read it: [ifcnext-paper.pdf](ifcnext-paper.pdf). The measurements are of version 0.7.0 (commit `a8ada1b`).

| Path | Content |
|---|---|
| `ifcnext.tex`, `refs.bib` | Source of the article |
| `data/` | Raw results (`.json`, `.csv`), and the tables and numbers made from them (`.tex`) |
| `figures/` | Figures made from the raw results, and two renders |
| `experiments/` | Scripts that measure, and the script that makes tables and figures |
| `preview/` | Pictures of the pages |

Every number in the evaluation comes from `data/`. No number in a table is typed by hand.

## Build the PDF

Needs TeX Live with `latexmk` and the extra fonts (`texlive-fonts-extra`, `texlive-science` on Ubuntu), and Python with `matplotlib` and `numpy`.

```sh
cd paper
python experiments/make_tables.py
latexmk -pdf ifcnext.tex
cp ifcnext.pdf ifcnext-paper.pdf
```

## Repeat the experiments

They were made on Linux with 4 cores, 16 GB of memory and 60 GB of free disk space. The scripts read
process memory from `/proc`, so they need Linux.

```sh
cargo build --release
cargo build --release --example gen
npm install --prefix bench/compare
npm install --prefix bindings/node
pip install ifcopenshell==0.9.0.post1 numpy matplotlib psutil bpy pillow
export IFC_MODELS=/path/to/a/folder    # the synthetic files are made here
export BENCH_CACHE=/path/to/a/cache    # deleted before each cold run
cd paper/experiments
```

| Script | Result | Time |
|---|---|---|
| `python scale.py 370000 5 1gb`, `3700000 3 10gb`, `11700000 2 34gb` | `scale_*.json` | 20 min |
| `python libraries.py MODELS --write` | `libraries.json` | 25 min |
| `python kernels.py MODELS` | `kernels.json` | 15 min |
| `python operations.py SCHEPENDOMLAAN ADVANCED SYNTHETIC_1GB` | `operations.json` | 5 min |
| `python analytic.py` | `analytic.json` | 1 min |
| `python corpus.py FOLDERS` | `corpus_files.json`, `corpus_products.csv.gz` | 25 min |
| `python adjudicate.py FOLDERS`, after `corpus.py` | `disagreements.json` | 1 min |
| `python fuzz.py 10000 FOLDERS` | `fuzz.json` | 1 min |
| `python repository.py` | `repository.json` | 1 s |
| `python render.py MODEL OUT.jpg` | `figures/render_*.jpg` | 1 min |

`MODELS` are the four files of the table below and a synthetic file made with
`target/release/examples/gen syn20k.ifc 20000`. `operations.py` expects that file next to the 1 GB file, which
`scale.py` keeps when `--keep` is added. `FOLDERS` are clones of the four repositories.

## Models

The files are not copied into this repository. Clone them at these commits. The community repository
needs Git LFS (1.2 GB): without it the clone holds only small pointer files, which the scripts skip.

| Source | Commit | License | Used for |
|---|---|---|---|
| [jakob-beetz/DataSetSchependomlaan](https://github.com/jakob-beetz/DataSetSchependomlaan) | `8e3f95e` | CC BY 4.0 | Schependomlaan, Utilities (`HB_Nutsvoorzieningen.ifc`), public files |
| [buildingSMART/Sample-Test-Files](https://github.com/buildingSMART/Sample-Test-Files) | `5030f65` | CC BY 4.0 | public files |
| [buildingsmart-community/Community-Sample-Test-Files](https://github.com/buildingsmart-community/Community-Sample-Test-Files) | `9246c02` | CC BY 4.0 | public files |
| [andrewisen/bim-whale-ifc-samples](https://github.com/andrewisen/bim-whale-ifc-samples) | `595fa90` | MIT | Advanced Project, Basic House, public files |
