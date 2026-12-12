"""Build and gather every example for a website release, with timings and sizes.

The steps, in order (name some to run only those, e.g. `gather`):
    clean    delete the stats
    build    build each example into its build folder with manchego's own search settings (the
             project file's, or --steps; the walks use every thread)
    gather   copy every built example (its .cmd, report, uncompressed page and README) into the
             release folder (default build/site/), with index.json and timings.csv

Every example but `minimal` (the test template) takes part, one after another; --only and --skip
choose. A failed example is reported and the rest still run.

Each step's results go into build/process_examples/stats.json, kept across runs, so a step can be
run again alone: per example and step the command, its start, wall clock seconds, exit code and
bytes. build/process_examples/timings.csv has a row per example from them; logs go to build/process_examples/logs/<name>_<step>.log.

It refuses to run while the repository has uncommitted changes (--force runs anyway), so the release
is a commit; index.json says which, and lists any changes.

Everything it writes, but the example folders' own build folders, goes under manchego/build/.

From manchego/:  python tools/process_examples.py [STEP ...] [--steps N] [--seed N] [--only a,b] [--skip a,b]
                     [--out DIR] [--force] [--no-cargo]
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
            cmd = [EXE, project, *(['--steps', args.walk_steps] if args.walk_steps else []), '--seed', str(args.seed), '--quiet', '--verbose', '--clean']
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
        readme = os.path.join(os.path.dirname(project), 'README.md')
        if os.path.isfile(readme):
            shutil.copy2(readme, dest)
        entry = {'name': name, 'file': f'{name}/{file}.cmd', 'build': b}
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


if __name__ == '__main__':
    sys.exit(main())
