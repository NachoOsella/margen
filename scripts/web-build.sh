#!/usr/bin/env bash
# Build Margen Web into a static folder for GitHub Pages or a local server.
#
# The steps follow the pinned Rune revision's scripts/web-build.sh for one package: build the
# cdylib for wasm32, generate the bindings with the wasm-bindgen version from Cargo.lock, stage
# the files, copy the full Inter faces Rune fetches beside app.js, and write a page that loads
# only ./app.js and ./app_bg.wasm, so the folder works at / and under /Margen/ alike.
set -euo pipefail

package=margen-web
out=dist/web
debug=false
opt=false
check_only=false
usage="usage: ${0##*/} [--out DIR] [--debug] [--opt] [--check-only]
  --out DIR     static output folder (default: dist/web)
  --debug       fast build instead of a small one (web-dev profile; skips --opt)
  --opt         run wasm-opt -Oz on app_bg.wasm when wasm-opt is installed
  --check-only  validate the Wasm target and pinned wasm-bindgen CLI without building"

while (($#)); do
    case "$1" in
        --out) out=${2:?--out needs a directory}; shift 2 ;;
        --debug) debug=true; shift ;;
        --opt) opt=true; shift ;;
        --check-only) check_only=true; shift ;;
        -h|--help) echo "$usage"; exit 0 ;;
        *) echo "unknown option: $1" >&2; echo "$usage" >&2; exit 2 ;;
    esac
done

invocation_dir=$PWD
root=$(CDPATH= cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
case $out in
    /*) ;;
    *) out="$invocation_dir/$out" ;;
esac
cd "$root"

command -v python3 >/dev/null 2>&1 || { echo "error: python3 is required to read Cargo.lock" >&2; exit 1; }
python3 -c 'import tomllib' 2>/dev/null || { echo "error: python3 3.11 or newer is required to read Cargo.lock" >&2; exit 1; }

# Build with the toolchain's own cargo rather than a `cargo` wrapper on PATH, which may run the
# build on another machine and leave no wasm here. Set CARGO to choose a cargo binary.
cargo=${CARGO:-$(rustup which cargo 2>/dev/null || command -v cargo || true)}
if [[ -z $cargo ]]; then
    echo "error: cargo was not found; install the toolchain named in rust-toolchain.toml" >&2
    exit 2
fi
# Calling the toolchain's cargo directly skips rustup's proxy, so pin the toolchain for the rustc
# it runs too: build scripts compile outside the repo, where rust-toolchain.toml can't reach.
if [[ -z ${RUSTUP_TOOLCHAIN:-} ]] && toolchain=$(rustup show active-toolchain 2>/dev/null); then
    export RUSTUP_TOOLCHAIN=${toolchain%% *}
fi

meta=$("$cargo" metadata --format-version 1 --no-deps)
selection=$(python3 -c '
import json, sys
meta = json.load(sys.stdin)
package = next((p for p in meta["packages"] if p["name"] == sys.argv[1]), None)
if package is None:
    sys.exit(f"{sys.argv[1]} is not a workspace member")
targets = [t for t in package["targets"] if "cdylib" in t["crate_types"]]
if len(targets) != 1:
    sys.exit(f"{sys.argv[1]} must have exactly one cdylib target, found {len(targets)}")
print(meta["workspace_root"])
print(meta["target_directory"])
print(targets[0]["name"])
' "$package" <<< "$meta")
ws=$(sed -n '1p' <<< "$selection")
target=$(sed -n '2p' <<< "$selection")
name=$(sed -n '3p' <<< "$selection")

# The wasm-bindgen CLI must match the build dependency exactly; the lockfile is the only source.
version=$(python3 -c '
import sys, tomllib
with open(sys.argv[1], "rb") as lock:
    packages = tomllib.load(lock).get("package", [])
versions = sorted({p["version"] for p in packages if p.get("name") == "wasm-bindgen"})
if len(versions) != 1:
    sys.exit(f"expected one wasm-bindgen package in {sys.argv[1]}, found {len(versions)}")
print(versions[0])
' "$ws/Cargo.lock")
install_hint="cargo install --locked wasm-bindgen-cli --version $version"

wasm_target=installed
sysroot=$(rustc --print sysroot 2>/dev/null || true)
if [[ -z $sysroot || ! -d "$sysroot/lib/rustlib/wasm32-unknown-unknown" ]]; then
    wasm_target=missing
fi

# Prefer PATH, but also accept the folder `cargo install` writes to, which a shell that was open
# before the install may not have picked up yet.
bindgen_bin=$(command -v wasm-bindgen 2>/dev/null || true)
if [[ -z $bindgen_bin && -x ${CARGO_HOME:-$HOME/.cargo}/bin/wasm-bindgen ]]; then
    bindgen_bin=${CARGO_HOME:-$HOME/.cargo}/bin/wasm-bindgen
fi
bindgen_state=missing
bindgen_version=
if [[ -n $bindgen_bin ]]; then
    bindgen_version=$("$bindgen_bin" --version 2>/dev/null || true)
    if [[ $bindgen_version == "wasm-bindgen $version" ]]; then
        bindgen_state=ok
    else
        bindgen_state=mismatch
    fi
fi

if $check_only; then
    problems=0
    echo "margen-web web build preflight"
    echo "  repository:               $root"
    echo "  output folder:            $out"
    echo "  Cargo.lock wasm-bindgen:  $version"
    echo "  margen-web cdylib target: $name"
    if [[ $wasm_target == installed ]]; then
        echo "  wasm32-unknown-unknown:   installed"
    else
        echo "  wasm32-unknown-unknown:   missing"
        echo "error: the wasm32-unknown-unknown target is not installed for $(rustc --version 2>/dev/null || echo rustc)" >&2
        echo "install it with: rustup target add wasm32-unknown-unknown" >&2
        problems=$((problems + 1))
    fi
    case $bindgen_state in
        ok)
            echo "  wasm-bindgen CLI:         $bindgen_version"
            ;;
        missing)
            echo "  wasm-bindgen CLI:         missing"
            echo "error: wasm-bindgen $version is not installed" >&2
            echo "install it with: $install_hint" >&2
            problems=$((problems + 1))
            ;;
        mismatch)
            echo "  wasm-bindgen CLI:         $bindgen_version (expected wasm-bindgen $version)"
            echo "error: the wasm-bindgen CLI does not match Cargo.lock" >&2
            echo "install the matching CLI with: $install_hint --force" >&2
            problems=$((problems + 1))
            ;;
    esac
    if ((problems > 0)); then
        echo "preflight failed" >&2
        exit 1
    fi
    echo "preflight ok"
    exit 0
fi

if [[ $wasm_target != installed ]]; then
    echo "error: the wasm32-unknown-unknown target is not installed for $(rustc --version 2>/dev/null || echo rustc)" >&2
    echo "install it with: rustup target add wasm32-unknown-unknown" >&2
    exit 2
fi
if [[ $bindgen_state != ok ]]; then
    if [[ $bindgen_state == missing ]]; then
        echo "error: wasm-bindgen was not found; $package needs version $version from Cargo.lock" >&2
    else
        echo "error: $bindgen_version does not match Cargo.lock, which pins wasm-bindgen $version" >&2
    fi
    echo "install the matching CLI: $install_hint" >&2
    exit 2
fi

if $debug; then
    # The debug profile without debug info, with dependencies at opt-level 1: an edit rebuilds
    # only this package, unoptimized, while Rune and the rest stay fast at run time.
    profile=web-dev
    build=(--profile web-dev --config 'profile.web-dev.inherits="dev"' --config 'profile.web-dev.debug=0'
        --config 'profile.web-dev.package."*".opt-level=1')
    # `"*"` covers only non-members, so name the workspace members this package depends on.
    while IFS= read -r member; do
        if [[ -n $member ]]; then
            build+=(--config "profile.web-dev.package.\"$member\".opt-level=1")
        fi
    done < <(python3 -c '
import json, sys
meta = json.load(sys.stdin)
by_name = {p["name"]: p for p in meta["packages"]}
todo, seen = [sys.argv[1]], set()
while todo:
    for dep in by_name[todo.pop()]["dependencies"]:
        if dep.get("path") and dep["name"] in by_name and dep["name"] not in seen and dep["kind"] is None:
            seen.add(dep["name"])
            todo.append(dep["name"])
print("\n".join(sorted(seen - {sys.argv[1]})))
' "$package" <<< "$meta")
    opt=false
else
    profile=release
    build=(--release)
    # Defaults for size; set any of these to override, e.g. CARGO_PROFILE_RELEASE_LTO=fat for a
    # smaller, slower build.
    export CARGO_PROFILE_RELEASE_OPT_LEVEL=${CARGO_PROFILE_RELEASE_OPT_LEVEL:-s} \
        CARGO_PROFILE_RELEASE_LTO=${CARGO_PROFILE_RELEASE_LTO:-thin} \
        CARGO_PROFILE_RELEASE_CODEGEN_UNITS=${CARGO_PROFILE_RELEASE_CODEGEN_UNITS:-1} \
        CARGO_PROFILE_RELEASE_DEBUG=${CARGO_PROFILE_RELEASE_DEBUG:-0} \
        CARGO_PROFILE_RELEASE_STRIP=${CARGO_PROFILE_RELEASE_STRIP:-debuginfo}
    # Panic messages carry source paths; keep the builder's home folder out of a page served to
    # everyone. rustc applies the last matching prefix, so the narrower cargo home comes second.
    export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/home --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
fi

artifact="$target/wasm32-unknown-unknown/$profile/${name//-/_}.wasm"

# Rune's default fonts embed Inter cut to Latin, Greek and Cyrillic text and fetch the full faces
# from beside app.js once the first frame is up. Locate them in the build's dep-info first
# (normalizing Windows backslashes and Make-escaped spaces); Cargo omits non-path (git/registry)
# crates from dep-info, so fall back to following the package's resolved dependencies in cargo
# metadata when dep-info has no match.
copy_inter_faces() {
    local dep=$1 dest=$2 cut= dir= has_dep=0 need_meta=1 full_meta= face=
    local faces=(Inter-Regular.ttf Inter-Medium.ttf Inter-SemiBold.ttf)
    if [[ -f $dep ]]; then
        has_dep=1
        cut=$(awk '
            {
                gsub(/\r$/, "")
                gsub(/\\ /, "\034")
                gsub(/\\/, "/")
                n = split($0, a, /[ \t]+/)
                for (i = 1; i <= n; i++) {
                    gsub(/\034/, " ", a[i])
                    sub(/:$/, "", a[i])
                    if (a[i] ~ /(^|\/)assets\/web\/first\/Inter-Regular\.ttf$/) {
                        print a[i]
                        exit
                    }
                }
            }
        ' "$dep") || return 1
        cut=${cut%$'\r'}
        if [[ -n $cut ]]; then
            dir=${cut%/first/Inter-Regular.ttf}
        fi
    fi
    if [[ -z $dir && $has_dep == 1 && -f "${ws:-}/Cargo.lock" ]]; then
        # Dep-info already covers every path dependency. Only fall back to `cargo metadata` when
        # the lockfile contains a non-path (git/registry) `rune` crate; otherwise `cargo metadata`
        # tries to resolve unrelated workspace members whose crates were never fetched.
        need_meta=$(python3 -c '
import sys, tomllib
packages = tomllib.load(open(sys.argv[1], "rb")).get("package", [])
print("1" if any(p.get("name") == "rune" and p.get("source") for p in packages) else "0")
' "$ws/Cargo.lock") || return 1
        need_meta=${need_meta%$'\r'}
    fi
    if [[ -z $dir && $need_meta == 1 ]]; then
        if ! full_meta=$("$cargo" metadata --format-version 1 --offline --filter-platform wasm32-unknown-unknown 2>/dev/null); then
            if ! full_meta=$("$cargo" metadata --format-version 1 --filter-platform wasm32-unknown-unknown); then
                echo "failed to locate Rune's Inter faces: cargo metadata failed" >&2
                return 1
            fi
        fi
        dir=$(python3 -c '
import json, sys
meta = json.load(sys.stdin)
pkg_name, kind, has_dep = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
packages = {p["id"]: p for p in meta["packages"]}
members = set(meta.get("workspace_members", []))
root = next((p["id"] for p in meta["packages"] if p["id"] in members and p["name"] == pkg_name), None)
if root is None:
    root = next((p["id"] for p in meta["packages"] if p["name"] == pkg_name), None)
if root is None:
    sys.exit(f"failed to locate Rune Inter faces: package {pkg_name!r} not in cargo metadata")
resolve = meta.get("resolve") or {}
nodes = {n["id"]: n for n in resolve.get("nodes", [])}
if root not in nodes:
    sys.exit(f"failed to locate Rune Inter faces: package {pkg_name!r} missing from the resolve graph")
seen, todo, runes = {root}, [root], []
while todo:
    current = todo.pop()
    node = nodes.get(current)
    if node is None:
        continue
    if packages[current]["name"] == "rune":
        runes.append((packages[current], node))
    allow_dev = current == root and kind == "example"
    for dep in node.get("deps", []):
        kinds = dep.get("dep_kinds") or [{"kind": None}]
        if not any(k.get("kind") is None or (allow_dev and k.get("kind") == "dev") for k in kinds):
            continue
        pkg_id = dep["pkg"]
        if pkg_id not in seen and pkg_id in packages:
            seen.add(pkg_id)
            todo.append(pkg_id)
embedded = [p for p, n in runes if "embedded-fonts" in n.get("features", []) and not (has_dep and p.get("source") is None)]
if not embedded:
    sys.exit(0)
dirs = set()
for p in embedded:
    parts = p["manifest_path"].replace("\\", "/").rsplit("/", 1)
    dirs.add((parts[0] + "/assets/web") if len(parts) == 2 else "assets/web")
if len(dirs) != 1:
    sys.exit("failed to locate Rune Inter faces: multiple rune packages with embedded-fonts found")
sys.stdout.write(next(iter(dirs)))
' "$package" lib "$has_dep" <<< "$full_meta") || return 1
        dir=${dir%$'\r'}
    fi
    if [[ -n $dir ]]; then
        if [[ $dir != /* && $dir != [A-Za-z]:/* && -n ${ws:-} && -d "$ws/$dir" ]]; then
            dir="$ws/$dir"
        fi
        for face in "${faces[@]}"; do
            if [[ ! -f "$dir/$face" ]]; then
                echo "missing Rune's full Inter face: $dir/$face" >&2
                return 1
            fi
            cp "$dir/$face" "$dest/"
        done
        echo "Copied the full Inter faces from $dir"
    fi
}

start=$SECONDS
"$cargo" build -p "$package" --lib --target wasm32-unknown-unknown --locked "${build[@]}"
if [[ ! -f $artifact ]]; then
    echo "cargo finished but $artifact is missing. If cargo ran on another machine, set CARGO to a local cargo binary." >&2
    exit 1
fi

# Stage beside the output and move each entry into place, so a page loading mid-build never gets
# app.js and app_bg.wasm from different builds.
next="$out/.next"
rm -rf "$next"
mkdir -p "$next"
# A release build drops the function-name section (over 40% of an unoptimized wasm); a --debug
# build keeps it so panics and profiles name their functions.
bindgen=(--target web --no-typescript --out-dir "$next" --out-name app)
$debug || bindgen+=(--remove-name-section)
"$bindgen_bin" "${bindgen[@]}" "$artifact"

if $opt; then
    if command -v wasm-opt >/dev/null 2>&1; then
        wasm-opt -Oz --enable-bulk-memory --enable-nontrapping-float-to-int --enable-sign-ext \
            --enable-reference-types --enable-exception-handling \
            "$next/app_bg.wasm" -o "$next/app_bg.opt.wasm"
        mv "$next/app_bg.opt.wasm" "$next/app_bg.wasm"
    else
        echo "warning: --opt was given but wasm-opt is not on PATH; skipped the size pass" >&2
    fi
fi

if ! copy_inter_faces "${artifact%.wasm}.d" "$next"; then
    echo "failed to copy Rune's full Inter faces into $next" >&2
    exit 1
fi

# Reuse the reader's branding, but make the vault bundle installable on its own.
cp apps/margen-web/manifest.webmanifest "$next/"
cp apps/margen-web-next/public/{favicon.svg,icon-192.png,icon-512.png} "$next/"

mkdir -p "$out"
for entry in "$next"/*; do
    if [[ -d $entry ]]; then
        rm -rf "${out:?}/$(basename "$entry")"
    fi
    mv -f "$entry" "$out/"
done
rm -rf "$next"

# GitHub Pages runs Jekyll unless this file exists, and Jekyll would drop files and folders whose
# names start with an underscore. The comment keeps the file non-empty for the deploy sanity check.
printf '%s\n' '# no Jekyll: these files are already static' > "$out/.nojekyll"

# Always rewritten: a Pages deploy must never publish a stale shell that names an old bundle.
cat > "$out/index.html" <<'HTML'
<!doctype html>
<!-- generated by scripts/web-build.sh: the next build replaces this file -->
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<meta name="referrer" content="no-referrer">
<meta name="color-scheme" content="light dark">
<meta name="description" content="Margen, Markdown notes for class, work and exams.">
<title>Margen Vault</title>
<meta name="theme-color" content="#f9f5d7" media="(prefers-color-scheme: light)">
<meta name="theme-color" content="#1d2021" media="(prefers-color-scheme: dark)">
<link rel="icon" type="image/svg+xml" href="./favicon.svg">
<link rel="manifest" href="./manifest.webmanifest">
<style>
:root{color-scheme:light dark}
html,body{margin:0;width:100%;height:100%;overflow:hidden;overscroll-behavior:none}
body{font:16px/1.5 ui-monospace,"JetBrains Mono",SFMono-Regular,Menlo,monospace;background:#f9f5d7;color:#654735;-webkit-text-size-adjust:100%}
@media (prefers-color-scheme:dark){body{background:#1d2021;color:#d4be98}}
#status{position:fixed;inset:0;z-index:3;display:flex;align-items:center;justify-content:center;padding:24px;font-size:15px;opacity:.65;pointer-events:none}
#notice{position:fixed;inset:0;z-index:4;display:flex;align-items:center;justify-content:center;padding:24px;overflow:auto;background:inherit;text-align:left}
#notice div{max-width:34em}
#notice p{margin:0 0 14px}
#notice strong{font-weight:600}
#notice .detail{margin-top:18px;font:13px/1.5 ui-monospace,SFMono-Regular,Menlo,monospace;opacity:.6;word-break:break-word}
#gpu-notice{position:fixed;left:50%;bottom:calc(12px + env(safe-area-inset-bottom,0px));z-index:4;transform:translateX(-50%);max-width:min(34em,calc(100% - 24px));padding:10px 14px;border-radius:12px;background:rgba(18,16,14,.9);color:#f4efe8;font-size:13px;line-height:1.45;text-align:center;pointer-events:none}
#status[hidden],#notice[hidden],#gpu-notice[hidden]{display:none}
</style>
</head>
<body>
<div id="status" role="status" aria-live="polite">Loading Margen…</div>
<div id="notice" role="alert" hidden>
<div>
<p><strong>Margen could not start.</strong> This browser may not support WebAssembly, WebGPU, or WebGL2, or the app files did not load. Try a current Chrome, Edge, Firefox, or Safari.</p>
<p lang="es"><strong>No se pudo iniciar Margen.</strong> Es posible que este navegador no admita WebAssembly, WebGPU ni WebGL2, o que los archivos de la aplicación no se hayan cargado. Prueba con una versión reciente de Chrome, Edge, Firefox o Safari.</p>
</div>
</div>
<div id="gpu-notice" role="status" hidden>Margen is running without GPU acceleration. Some effects may look simpler.<br><span lang="es">Margen funciona sin aceleración por GPU. Algunos efectos pueden verse más simples.</span></div>
<script type="module">
const status = document.getElementById('status');
const notice = document.getElementById('notice');
const gpuNotice = document.getElementById('gpu-notice');

// Rune reports a permanent fallback off the GPU while it keeps drawing on its CPU canvas.
window.addEventListener('runegpufallback', (event) => {
    gpuNotice.hidden = false;
    console.warn('Margen fell back off the GPU', event.detail && event.detail.stage, event.detail && event.detail.reason);
});

try {
    if (typeof WebAssembly !== 'object' || typeof WebAssembly.instantiate !== 'function') {
        throw new Error('WebAssembly is not available in this browser.');
    }
    // Load inside the try block so a failed app.js or snippet load uses the same notice.
    const { default: init } = await import('./app.js');
    await init({ module_or_path: new URL('./app_bg.wasm', import.meta.url) });
    status.remove();
} catch (error) {
    status.hidden = true;
    notice.hidden = false;
    if (error) {
        // Never echo a URL fragment: a pairing token travels there until the app consumes it.
        const detail = document.createElement('p');
        detail.className = 'detail';
        detail.textContent = String((error && error.message) || error).split('#')[0];
        notice.querySelector('div').appendChild(detail);
        console.error(detail.textContent);
    }
}
</script>
</body>
</html>
HTML

python3 -c '
import gzip, pathlib, sys
for path in sys.argv[1:]:
    data = pathlib.Path(path).read_bytes()
    print(f"{path}: {len(data):,} bytes raw, {len(gzip.compress(data, mtime=0)):,} bytes gzip")
' "$out/app.js" "$out/app_bg.wasm"
echo "Built $profile in $((SECONDS - start)) s. Static folder: $out"
if $debug; then
    echo "Debug build: do not publish it."
fi
echo "Serve it over HTTP: python3 -m http.server 8000 -d $out"
