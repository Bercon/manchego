"""Build and gather every example for a website release, with timings and sizes.

The steps, in order (name some to run only those, e.g. `gather`):
    clean    delete the stats
    build    build each example into its build folder with manchego's own search settings (the
             project file's, or --steps; the walks use every thread)
    gather   copy every built example (its .cmd, report and uncompressed page) into the
             release folder (default build/site/), with index.html, index.json and timings.csv

Every example but `minimal` (the test template) takes part, one after another; --only and --skip
choose. A failed example is reported and the rest still run.

Each step's results go into build/process_examples/stats.json, kept across runs, so a step can be
run again alone: per example and step the command, its start, wall clock seconds, exit code and
bytes. build/process_examples/timings.csv has a row per example from them; logs go to build/process_examples/logs/<name>_<step>.log.

It refuses to run while the repository has uncommitted changes (--force runs anyway), so the release
is a commit; index.json says which, and lists any changes.

Everything it writes, but the example folders' own build folders, goes under manchego/build/.

From manchego/:  python tools/process_examples.py [STEP ...] [--steps N] [--seed N] [--only a,b] [--skip a,b]
                     [--walks N] [--out DIR] [--force] [--no-cargo]
                 python tools/process_examples.py --list
"""
import argparse, csv, datetime, json, os, re, shutil, subprocess, sys, time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EXE = os.path.join(ROOT, 'target', 'release', 'manchego.exe' if os.name == 'nt' else 'manchego')
WORK = os.path.join(ROOT, 'build', 'process_examples')
STATS = os.path.join(WORK, 'stats.json')
TIMINGS = os.path.join(WORK, 'timings.csv')
STEPS = ['clean', 'build', 'gather']
SKIPPED = {'minimal'}


def git(*args):
    return subprocess.run(['git', *args], cwd=ROOT, capture_output=True, text=True).stdout.strip()


def dirty(allowed=lambda path: False):
    """The repository's uncommitted changes (git status --porcelain lines) but the allowed paths."""
    lines = subprocess.run(['git', 'status', '--porcelain'], cwd=ROOT, capture_output=True, text=True, check=True).stdout.splitlines()
    return [l for l in lines if not allowed(l[3:].strip().strip('"'))]


def examples():
    """(name, project file) of every example."""
    out = []
    for name in sorted(os.listdir(os.path.join(ROOT, 'examples'))):
        project = os.path.join(ROOT, 'examples', name, 'manchego.yaml')
        if os.path.isfile(project):
            out.append((name, project))
    return out


def output_of(project, name):
    """(the output folder, the file name) the project file sets."""
    text = open(project, encoding='utf-8').read()
    d = re.search(r'^output:.*\bdir:\s*"?([^",}]+)"?', text, re.M)
    n = re.search(r'^output:.*\bname:\s*"?([^",}]+)"?', text, re.M)
    return os.path.join(os.path.dirname(project), d.group(1).strip() if d else 'build'), (n.group(1).strip() if n else name)


def short_command(cmd):
    """The command as text, `manchego` for the executable and paths relative to manchego/."""
    return ' '.join('manchego' if c == EXE else os.path.relpath(c, ROOT).replace(os.sep, '/') if os.path.isabs(c) else c for c in cmd)


def duration(secs):
    return f'{secs:.0f} s' if secs < 120 else f'{secs / 60:.0f} min' if secs < 7200 else f'{secs / 3600:.1f} h'


def load_stats():
    return json.load(open(STATS, encoding='utf-8')) if os.path.isfile(STATS) else {}


def save_stats(stats):
    os.makedirs(WORK, exist_ok=True)
    with open(STATS, 'w', encoding='utf-8') as f:
        json.dump(stats, f, indent=2)
        f.write('\n')
    write_timings(stats)


def write_timings(stats):
    """timings.csv: a row per example, the build's steps per walk, wall clock seconds and bytes (FAILED for
    a failed build, empty for one not run), and its walks."""
    with open(TIMINGS, 'w', newline='', encoding='utf-8') as f:
        w = csv.writer(f)
        w.writerow(['example', 'budget', 'steps', 'seconds', 'bytes', 'walks', 'cpus'])
        for name in sorted(stats):
            e = stats[name].get('build')
            row = [name, e.get('budget', '') if e else '']
            row += [e.get('steps', ''), e['seconds'], e['bytes'] if e['exit_code'] == 0 else 'FAILED'] if e else ['', '', '']
            row += [e.get('walks', '') if e else '', e.get('cpus', '') if e else '']
            w.writerow(row)


def run(name, step, cmd):
    """Runs one manchego command, its output in its log: its stats entry (bytes, budget and fits from
    a build's output)."""
    log_dir = os.path.join(WORK, 'logs')
    os.makedirs(log_dir, exist_ok=True)
    log = os.path.join(log_dir, f'{name}_{step}.log')
    started = datetime.datetime.now().isoformat(timespec='seconds')
    t = time.perf_counter()
    with open(log, 'w', encoding='utf-8') as f:
        f.write(' '.join(cmd) + '\n\n')
        f.flush()
        code = subprocess.run(cmd, cwd=ROOT, stdout=f, stderr=subprocess.STDOUT).returncode
    secs = time.perf_counter() - t
    text = open(log, encoding='utf-8', errors='replace').read()
    entry = {'command': short_command(cmd), 'started': started, 'seconds': round(secs, 1),
             'exit_code': code, 'bytes': None, 'cpus': os.cpu_count()}
    if code != 0:
        tail = text.strip().splitlines()[-1:]
        entry['error'] = tail[0] if tail else 'no output'
        print(f'    FAILED after {secs:.0f} s: {entry["error"]} (see {os.path.relpath(log, ROOT)})', flush=True)
        return entry, text
    m = re.search(r'\.cmd \((\d+) bytes, budget (\d+): (\w+)', text)
    if m:
        entry.update(bytes=int(m.group(1)), budget=int(m.group(2)), fits=m.group(3) == 'OK')
    st = re.search(r'^Search: .*\((\d+) steps', text, re.M)
    if st:
        entry['steps'] = int(st.group(1))
    w = re.search(r'^Walks: (\d+) at queue (\d+)', text, re.M)
    if w:
        entry.update(walks=int(w.group(1)), queue=int(w.group(2)))
    return entry, text


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n\n')[0], formatter_class=argparse.RawDescriptionHelpFormatter,
                                 epilog='\n\n'.join(__doc__.split('\n\n')[1:2]))
    ap.add_argument('steps', nargs='*', metavar='STEP', help=f'steps to run (default all: {" ".join(STEPS)})')
    ap.add_argument('--steps', dest='walk_steps', help='the builds\' steps per walk: 200000, 200k, 1.5m (default: the project file\'s, or manchego\'s)')
    ap.add_argument('--seed', type=int, default=0, help='the builds\' base seed (default 0)')
    ap.add_argument('--walks', help='the builds\' walks (default: manchego\'s, threads / queue); they change the result, '
                    'so a machine with fewer threads gives the same files with the walks of a bigger one')
    ap.add_argument('--only', help='comma-separated examples (default: all but minimal)')
    ap.add_argument('--skip', help='comma-separated examples to leave out')
    ap.add_argument('--out', default=os.path.join(ROOT, 'build', 'site'), help='the release folder (default build/site)')
    ap.add_argument('--force', action='store_true', help='run even if the repository has uncommitted changes')
    ap.add_argument('--no-cargo', action='store_true', help="don't run cargo build --release first")
    ap.add_argument('--list', action='store_true', help='list the examples, run nothing')
    args = ap.parse_args()
    if bad := [s for s in args.steps if s not in STEPS]:
        ap.error(f'no such step: {", ".join(bad)} (the steps: {" ".join(STEPS)})')
    todo = [s for s in STEPS if s in args.steps] if args.steps else STEPS

    found = examples()
    if args.list:
        for name, _ in found:
            print(name + (' (left out unless --only names it)' if name in SKIPPED else ''))
        return 0
    only = set(args.only.split(',')) if args.only else None
    skip = set(args.skip.split(',')) if args.skip else set()
    unknown = ((only or set()) | skip) - {n for n, _ in found}
    if unknown:
        sys.exit(f'process_examples: no such example: {", ".join(sorted(unknown))}')
    chosen = [(n, p) for n, p in found if n not in skip and (n in only if only else n not in SKIPPED)]
    if not chosen:
        sys.exit('process_examples: no examples')

    if not args.force and (changes := dirty()):
        shown = ''.join(f'\n  {l}' for l in changes[:10]) + (f'\n  ... and {len(changes) - 10} more' if len(changes) > 10 else '')
        sys.exit(f'process_examples: the repository has uncommitted changes, so the release would belong to no commit:{shown}\n'
                 'Commit or stash them, or pass --force.')
    if not args.no_cargo and 'build' in todo:
        subprocess.run(['cargo', 'build', '--release', '--quiet'], cwd=ROOT, check=True)

    stats = load_stats()
    start_all = time.time()
    failed = 0
    for step in todo:
        if step == 'gather':
            continue
        print(f'\n== {step}', flush=True)
        for i, (name, project) in enumerate(chosen, 1):
            s = stats.setdefault(name, {})
            tag = f'[{i}/{len(chosen)}] {name}'
            if step == 'clean':
                stats.pop(name)
                print(f'{tag}: stats deleted')
                continue
            cmd = [EXE, project, *(['--steps', args.walk_steps] if args.walk_steps else []), *(['--walks', args.walks] if args.walks else []),
                   '--seed', str(args.seed), '--quiet', '--verbose', '--clean']
            print(f'{tag}: build {short_command(cmd[2:])} ...', flush=True)
            entry, text = run(name, step, cmd)
            if entry['exit_code'] == 0:
                note = ' OVER BUDGET' if entry.get('fits') is False else ''
                walks = f", {entry['walks']} walks at queue {entry['queue']}" if 'walks' in entry else ''
                print(f'    {entry["bytes"]} bytes in {duration(entry["seconds"])}{walks}{note}', flush=True)
            else:
                failed += 1
            s[step] = entry
            save_stats(stats)
    save_stats(stats)

    if 'gather' in todo:
        gather(args, stats)

    print(f'\nDone in {(time.time() - start_all) / 60:.1f} min. Stats: {os.path.relpath(TIMINGS, ROOT)}\n')
    print(f'{"example":20} {"budget":>6} {"build":>14}')
    for name, _ in chosen:
        b = stats.get(name, {}).get('build')
        cell = '' if not b else 'FAILED' if b['exit_code'] else f'{b["bytes"]} {duration(b["seconds"]):>6}'
        print(f'{name:20} {(b or {}).get("budget", ""):>6} {cell:>14}')
    return 1 if failed else 0


def gather(args, stats):
    """The release folder from every example built (not only the chosen ones), anew."""
    out = os.path.abspath(args.out)
    print(f'\n== gather into {out}', flush=True)
    if os.path.isdir(out):
        shutil.rmtree(out)
    os.makedirs(out)
    projects = {n: p for n, p in examples()}
    index = {'commit': git('rev-parse', 'HEAD'), 'uncommitted': dirty(), 'examples': []}
    for name in sorted(stats):
        s = stats[name]
        b = s.get('build')
        if name not in projects or not b or b['exit_code'] != 0:
            print(f'    {name}: not built, left out')
            continue
        project = projects[name]
        build_dir, file = output_of(project, name)
        dest = os.path.join(out, name)
        os.makedirs(dest)
        for f in (f'{file}.cmd', f'{file}_report.html', f'{file}_uncompressed.html'):
            if os.path.isfile(os.path.join(build_dir, f)):
                shutil.copy2(os.path.join(build_dir, f), dest)
        entry = {'name': name, 'file': f'{name}/{file}.cmd', 'report': f'{name}/{file}_report.html',
                 'page': f'{name}/{file}_uncompressed.html', 'build': b, **about(name)}
        report = open(os.path.join(build_dir, f'{file}_report.html'), encoding='utf-8', errors='replace').read()
        rebuild = re.search(r'"command":"([^"]*)"', report)
        if rebuild:
            entry['rebuild'] = rebuild.group(1)
        packer = re.search(r'"packer":"([^"]*)"', report)
        if packer:
            index['packer'] = packer.group(1)
        index['examples'].append(entry)
        print(f'    {name}: {b["bytes"]} bytes')
    with open(os.path.join(out, 'index.json'), 'w', encoding='utf-8') as f:
        json.dump(index, f, indent=2)
        f.write('\n')
    if os.path.isfile(TIMINGS):
        shutil.copy2(TIMINGS, out)
    with open(os.path.join(out, 'index.html'), 'w', encoding='utf-8') as f:
        f.write(index_html(index))


def about(name):
    """The example's row in the README's results table: title, year, what it is and the original's
    size. Every example but `minimal` (the getting started one) must have a row: a missing or
    changed row stops the gather, rather than publish a page without them."""
    if name == 'minimal':
        return {'title': 'Minimal', 'about': 'The getting started example: a WebGL 1 shader in a 1 KB page'}
    readme = open(os.path.join(ROOT, 'README.md'), encoding='utf-8').read()
    m = re.search(r'^\| \[([^\]]+)\]\(examples/' + re.escape(name) + r'/?\) \| (\d+) \| ([^|]+) \| (\d+) \|', readme, re.M)
    if not m:
        sys.exit(f'process_examples: README.md\'s results table has no row for {name}, as '
                 f'| [Title](examples/{name}/) | year | what it is | original bytes | ...')
    return {'title': m.group(1), 'year': int(m.group(2)), 'about': m.group(3).strip(), 'original': int(m.group(4))}


def repo_url():
    """The GitHub page of the origin remote, or None."""
    url = git('remote', 'get-url', 'origin')
    m = re.match(r'(?:git@github\.com:|https://github\.com/)([^/]+/[^/]+?)(?:\.git)?/?$', url)
    return f'https://github.com/{m.group(1)}' if m else None


def logo_svg():
    """docs/manchego.svg, the wedge of manchego, on one line for inlining"""
    svg = open(os.path.join(ROOT, 'docs', 'manchego.svg'), encoding='utf-8').read()
    svg = re.sub(r'<!--.*?-->', '', svg, flags=re.S)
    svg = ''.join(line.strip() for line in svg.splitlines())
    return svg.replace(' width="62" height="46"', ' aria-hidden="true"', 1)


def logo_icon():
    """The logo as a data URL for the tab's icon"""
    svg = logo_svg().replace(' aria-hidden="true"', '').replace('"', "'")
    for c, q in (('%', '%25'), ('#', '%23'), ('<', '%3C'), ('>', '%3E')):
        svg = svg.replace(c, q)
    return 'data:image/svg+xml,' + svg


def index_html(index):
    """The release folder's front page: every example with its size, its build and its files."""
    from html import escape as e
    repo = repo_url()
    commit = index.get('commit', '')
    cards = {'start': [], 'intros': []}
    # the intros in the README's order: by year
    for x in sorted(index['examples'], key=lambda x: (x.get('year', 0), x['title'])):
        b = x['build']
        budget = b.get('budget')
        left = f'<span class="good">{budget - b["bytes"]} under</span>' if budget and b['bytes'] <= budget else \
            f'<span class="bad">{b["bytes"] - budget} over</span>' if budget else ''
        cards['start' if x['name'] == 'minimal' else 'intros'].append(f'''<article>
  <h2>{e(x['title'])}</h2>
  <p class="about">{e(x.get('about', ''))}{f' · {x["year"]}' if x.get('year') else ''}</p>
  <p class="size"><b>{b['bytes']}</b> bytes of {budget or '?'} {left}</p>
  {f'<p class="orig">The original production: {x["original"]} bytes</p>' if x.get('original') else ''}
  <p class="links"><a class="main" href="{e(x['page'])}">Run it</a> <a class="main" href="{e(x['report'])}">Report</a> <a href="{e(x['file'])}" download>.cmd</a></p>
</article>''')
    source = f'<a href="{repo}/tree/{commit}">{commit[:7]}</a>' if repo and commit else e(commit[:7])
    repo_link = f'<a href="{repo}">Manchego</a>' if repo else 'Manchego'
    return f'''<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Manchego examples</title>
<link rel="icon" href="{logo_icon()}">
<style>
:root {{ color-scheme: dark; --bg: #0f0f0f; --panel: #141414; --line: #262626; --fg: #c4c4c4; --muted: #8a8a8a; --accent: #f7b400;
  --mono: "Cascadia Code", Consolas, ui-monospace, Menlo, monospace; --sans: system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }}
body {{ margin: 0; background: radial-gradient(1200px 500px at 50% -200px, rgba(247, 180, 0, .10), transparent), var(--bg); color: var(--fg); font: 15px/1.5 var(--sans); }}
main {{ max-width: 1100px; margin: 0 auto; padding: 32px 20px 48px; }}
h1 {{ display: flex; align-items: center; gap: 12px; margin: 0 0 6px; font-size: 26px; color: #eee; }} h1 svg {{ width: 40px; height: 30px; flex: none; }}
.lead {{ margin: 0 0 8px; color: var(--muted); max-width: 70ch; }}
a {{ color: var(--accent); }}
.grid {{ display: grid; grid-template-columns: repeat(auto-fill, minmax(320px, 1fr)); gap: 16px; }}
article {{ display: flex; flex-direction: column; background: linear-gradient(180deg, #171511, var(--panel)); border: 1px solid rgba(247, 180, 0, .18);
  border-top: 3px solid rgba(247, 180, 0, .5); border-radius: 10px; padding: 16px 18px; }}
article:hover {{ border-color: rgba(247, 180, 0, .5); border-top-color: rgba(247, 180, 0, .75); }}
h2 {{ margin: 0 0 6px; font-size: 18px; color: #eee; }}
.about {{ margin: 0 0 12px; color: var(--muted); font-size: 14px; flex: 1; }}
.size {{ margin: 0 0 12px; }} .orig {{ margin: -10px 0 12px; color: var(--muted); font-size: 13px; }} .size b {{ font: 600 22px var(--mono); color: var(--accent); font-variant-numeric: tabular-nums; }}
.size span {{ margin-left: 6px; font-size: 13px; }} .good {{ color: var(--accent); }} .bad {{ color: #d73d32; }}
.links {{ display: flex; gap: 8px; margin: 0 0 10px; }}
.links a {{ padding: 4px 12px; border: 1px solid var(--line); border-radius: 6px; text-decoration: none; color: var(--fg); }}
.links a:hover {{ border-color: var(--muted); }} .links a.main {{ background: transparent; border-color: var(--accent); color: var(--accent); }}
.links a.main:hover {{ background: var(--accent); color: #0f0f0f; }}
h3 {{ margin: 28px 0 12px; font-size: 13px; font-weight: 600; letter-spacing: .06em; text-transform: uppercase; color: var(--muted); }}
footer {{ margin-top: 28px; color: var(--muted); font-size: 13px; }}
</style>
</head>
<body>
<main>
<h1>{logo_svg()} Manchego examples</h1>
<p class="lead">1 KB and 4 KB intros packed by {repo_link}. <b>Run it</b> opens the packed page in your browser;
the <b>Report</b> shows where every bit goes; the <b>.cmd</b> is the self-extracting entry for Windows.
The pages are rebuilt on every change, while the table in README.md isn't, so its sizes may differ slightly from these.</p>
{'<h3>Getting started</h3><div class="grid">' + chr(10).join(cards['start']) + '</div>' if cards['start'] else ''}
<h3>The intros</h3>
<div class="grid">
{chr(10).join(cards['intros'])}
</div>
<footer>Built from {source}{' with ' + e(index['packer']) if index.get('packer') else ''}.</footer>
</main>
</body>
</html>
'''


if __name__ == '__main__':
    sys.exit(main())
