"""Prototype: which unused items are called without being named, learnt from the installed
dependencies instead of from hand-written lists. Scores itself against verdicts.tsv.

    LYREBIRD_CORPUS_DIR=... python3 spike/unused_design.py [--show] [--without SIGNAL] set...

Each clone needs its dependencies: composer install --no-scripts --no-plugins --ignore-platform-reqs.
Projects without them are skipped. Regexes stand in for the parser the real version would use.

R0 most of a parent's family is never named      V1 a name built from pieces in a related package
R1 an app ancestor carries an attribute          V2 a class path written in a dependency
R2 named in a docblock annotation or type        V3 an ancestor the dependency is told to look for
R4 most of a namespace's family is never named   V4 a method an ancestor in a dependency declares
R5 an event name in YAML                         V5 a name a related package calls on objects
"""
import collections
import json
import os
import re
import subprocess
import sys

# Shorter starts and endings, such as `get`, would match nearly anything.
MIN = 4

def sources(vendor):
    for folder,dirs,files in os.walk(vendor):
        dirs.sort()
        for f in sorted(files):
            if f.endswith('.php'):
                path=os.path.join(folder,f)
                s=open(path,errors='replace').read()
                s=re.sub(r'/\*.*?\*/','',s,flags=re.S)
                s=re.sub(r'(?m)^\s*(//|#(?!\[)).*','',s)
                yield os.path.relpath(path,vendor),s

W=r'[A-Za-z_]*'
CALL=r'\((?:[^()\n]|\([^()\n]*\))*\)'
MIDDLE=rf'(?:\$\w+|[\w\\]+(?:::\w+)?{CALL})(?:(?:->|::)\w+(?:{CALL})?|\[[^\]\n]*\])*'
def signals(source):
    """starts, ends, pairs, names, types"""
    starts,ends,pairs,names,types=set(),set(),set(),set(),set()
    for a,b in re.findall(rf"'({W})'\s*\.\s*{MIDDLE}\s*\.\s*'({W})'",source): pairs.add((a,b))
    for a,b in re.findall(rf"sprintf\(\s*'({W})%s({W})'",source): pairs.add((a,b))
    for a,b in re.findall(rf'"({W})\{{?\$\w+(?:->\w+)*\}}?({W})"',source): pairs.add((a,b))
    starts.update(re.findall(rf"'({W})'\s*\.\s*(?=[\$\w\\])",source))
    ends.update(re.findall(rf"(?<=[\w\)\]\}}])\s*\.\s*'({W})'",source))
    starts.update(a for a,b in pairs if not b); ends.update(b for a,b in pairs if not a)
    for p in (rf"(?:method_exists|is_callable)\([^;\n]*?,\s*'(\w+)'",rf"\[\s*\$\w+(?:->\w+)*\s*,\s*'(\w+)'\s*\]",rf"(?i:call\w*hook\w*)\(\s*'(\w+)'"):
        names.update(re.findall(p,source))
    for arg in re.findall(r"(?:registerForAutoconfiguration|is_subclass_of|isSubclassOf|implementsInterface)\(((?:[^()\n]|\([^()\n]*\))*)\)",source):
        types.update(t.split('\\')[-1] for t in re.findall(r"([A-Za-z_\\]+)::class",arg))
    for s in (starts,ends,names,types): s.discard('')
    pairs.discard(('',''))
    return starts,ends,pairs,names,types

DECL=re.compile(r'(?m)^[ \t]*(?:(?:abstract|final|readonly)\s+)*(?:class|interface|trait)\s+(\w+)')

HEAD=re.compile(r'(?m)^[ \t]*((?:#\[.*\]\s*)*)(?:(?:abstract|final|readonly)\s+)*(class|interface|trait|enum)\s+(\w+)([^{;]*)\{')
def parse(s):
    """full name -> dict for each type in one file"""
    ns=re.search(r'(?m)^[ \t]*namespace\s+([\w\\]+)',s); ns=ns[1] if ns else ''
    heads=list(HEAD.finditer(s))
    top=s[:heads[0].start()] if heads else s
    uses={}
    for prefix,body in re.findall(r'(?m)^use\s+(?:([\w\\]+\\)\{)?([^;}]+)\}?\s*;',top):
        for c in body.split(','):
            w=c.split()
            if w: uses[w[2] if len(w)>2 else w[0].split('\\')[-1]]=(prefix+w[0]).lstrip('\\')
    def full(n):
        if n.startswith('\\'): return n[1:]
        first,_,rest=n.partition('\\')
        if first in uses: return uses[first]+('\\'+rest if rest else '')
        return f'{ns}\\{n}' if ns else n
    registered={full(t) for arg in re.findall(r'(?:registerForAutoconfiguration|is_subclass_of|isSubclassOf|implementsInterface)\(((?:[^()\n]|\([^()\n]*\))*)\)',s) for t in re.findall(r'([A-Za-z_\\]+)::class',arg)}
    out={}
    for i,h in enumerate(heads):
        body=s[h.end():heads[i+1].start() if i+1<len(heads) else len(s)]
        parents=[full(w) for m in re.findall(r'(?:extends|implements)\s+([\\\w,\s]+?)(?=\bextends\b|\bimplements\b|$)',h[4]) for w in re.split(r'[,\s]+',m) if w]
        parents+=[full(w.strip()) for m in re.findall(r'(?m)^[ \t]+use\s+([\\\w]+(?:\s*,\s*[\\\w]+)*)\s*[;{]',body) for w in m.split(',')]
        out[full(h[3])]={'name':h[3],'kind':h[2],'parents':parents,'methods':{m.lower() for m in re.findall(r'function\s+&?(\w+)\s*\(',body)},'attributes':re.findall(r'#\[\s*([\w\\]+)',h[1])}
    return out,registered

def vendor_folder(root):
    with open(os.path.join(root,'composer.json')) as manifest:
        return os.path.join(root,json.load(manifest).get('config',{}).get('vendor-dir','vendor'))

def vendor_of(root):
    types,packages,registered,paths={},{},set(),set()
    folder=vendor_folder(root)
    for path,s in sources(folder):
        package='/'.join(path.split('/')[:2])
        declared,found_here=parse(s)
        registered|=found_here
        for n,d in declared.items(): d['package']=package; types.setdefault(n,d)
        p=packages.setdefault(package,[set(),set(),set(),set()])
        if 'stub' in s.lower(): continue
        starts,ends,pairs,names,_=signals(s)
        for into,got in zip(p,(starts,ends,pairs,names)): into|=got
        paths|={x.replace('\\\\','\\') for x in re.findall(r"'((?:[A-Z]\w*\\{1,2})+[A-Z]\w*)(?:@\w+)?'",s)}
    return types,packages,registered,paths

def key(w): return re.sub(r'[-_$]','',w).lower()

def app_of(root):
    root=root.rstrip('/')+'/'
    vendor=os.path.relpath(vendor_folder(root),root)+'/'
    files=subprocess.run(['git','-C',root,'ls-files','-z','--cached','--others','--exclude-standard'],capture_output=True,text=True).stdout.split('\0')
    types,words,annotated,registered,by_path={},collections.Counter(),set(),set(),{}
    typed=collections.defaultdict(set); events=set()
    for f in sorted(files):
        path=root+f
        if not f or f.startswith(vendor) or not os.path.isfile(path): continue
        b=open(path,'rb').read()
        if b'\0' in b[:8000]: continue
        s=b.decode(errors='replace')
        if f.endswith('.php'):
            for doc in re.findall(r'/\*\*.*?\*/',s,flags=re.S):
                for a in re.findall(r'@[A-Z][\w\\]*\(([^)]*)\)',doc): annotated|=set(re.findall(r'\w+',a))
                for t in re.findall(r'@(?:var|param|return|property(?:-read|-write)?|mixin|extends|implements|method)\s+([^\s*]+)',doc):
                    for n in re.findall(r'[A-Z]\w+',t): typed[n].add(f)
            s=re.sub(r'/\*.*?\*/','',s,flags=re.S); s=re.sub(r'(?m)^\s*(//|#(?!\[)).*','',s)
            here,found_here=parse(s); by_path[f]=here
            registered|=found_here
            for n,d in here.items(): d['package']=None; d['path']=f; types[n]=d
        if f.endswith(('.yml','.yaml')):
            for e in re.findall(r'''\bevent:\s*['"]?([\w.]+)''',s): events.add('on'+''.join(w[:1].upper()+w[1:] for w in re.split(r'[._]',e)))
        for w in re.findall(r'[\w$-]+',s):
            w=w.strip('-')
            for x in [w]+(w.split('-') if '-' in w else []): words[key(x)]+=1
    return types,words,annotated,registered,by_path,typed,events

def rest_is_capitalised(rest): return rest[:1].isupper()
def built(name,starts,ends,pairs,words):
    """Whether the name is one of these patterns around something that is written somewhere."""
    stems=[name[len(a):] for a in starts if len(a)>=MIN and name.startswith(a) and rest_is_capitalised(name[len(a):])]
    stems+=[name[:-len(b)] for b in ends if len(b)>=MIN and name.endswith(b)]
    stems+=[name[len(a):-len(b)] for a,b in pairs if a and b and name.startswith(a) and name.endswith(b) and len(name)>len(a)+len(b) and rest_is_capitalised(name[len(a):])]
    return any(x and words[key(x)] for x in stems)

def evaluate(root,app,items):
    types,packages,registered,paths=vendor_of(root)
    mine,words,annotated,mine_registered,by_path,typed,events=app_of(root)
    every={**types,**mine}
    registered=registered|mine_registered
    def chain(full):
        seen,todo=[],[full]
        while todo:
            n=todo.pop(0)
            if n not in seen: seen.append(n); todo+=every.get(n,{}).get('parents',[])
        return seen
    families=collections.defaultdict(lambda:[0,0]); pools=collections.defaultdict(lambda:[0,0])
    for n,d in mine.items():
        unnamed=words[key(d['name'])]==1
        for p in d['parents']:
            for group,k in ((families,p.split('\\')[-1]),(pools,p.rpartition('\\')[0])):
                if k: group[k][0]+=unnamed; group[k][1]+=1
    convention=lambda c:c[0]>=5 and c[0]*5>=c[1]*4
    results=[]
    for path,name,verdict in items:
        is_class=' ' in name
        short=name.split()[1] if is_class else name.split('::')[0]
        here=by_path.get(path,{})
        full=next((n for n,d in here.items() if d['name']==short),None) if is_class or '::' in name else None
        fired=set()
        if full:
            up=chain(full)
            if every[full]['kind']=='trait':
                for n in mine:
                    if full in chain(n): up+=chain(n)
            gated=[packages[every[a]['package']] for a in up if every.get(a,{}).get('package') in packages]
            starts,ends,pairs,names=(set().union(*[g[i] for g in gated]) for i in range(4))
            if is_class:
                ancestors=up[1:]
                if any(every.get(a,{}).get('attributes') and every[a]['package'] is None for a in ancestors): fired.add('R1')
                if short in annotated or typed[short]-{path} or path in typed[short] and len(by_path[path])>1: fired.add('R2')
                direct=every[full]['parents']
                if any(convention(families[p.split('\\')[-1]]) for p in direct): fired.add('R0')
                if any(convention(pools[p.rpartition('\\')[0]]) for p in direct if '\\' in p): fired.add('R4')
                if built(short,set(),ends,pairs,words): fired.add('V1')
                if any('\\' in x and (full==x or full.endswith('\\'+x)) for x in paths): fired.add('V2')
                if any(a in registered and a in every for a in ancestors): fired.add('V3')
            else:
                method=name.split('::')[1]
                if any(method.lower() in every[a]['methods'] for a in up[1:] if every.get(a,{}).get('package')): fired.add('V4')
                if built(method,starts,set(),pairs,words): fired.add('V1')
                if every[full]['kind']=='trait' and method.endswith(short) and method[:-len(short)] in names: fired.add('V5')
                if method in names: fired.add('V5')
                if method in events: fired.add('R5')
        results.append((app,path,name,verdict,fired,full is not None or not (is_class or '::' in name)))
    return results

REPO_ONLY={'R0','R1','R2','R4','R5'}
ALL=REPO_ONLY|{'V1','V2','V3','V4','V5'}

def score(results,using,label):
    kept=[r for r in results if not r[4]&using]
    right=sum(r[3]=='right' for r in kept)
    total=sum(r[3]=='right' for r in results)
    print(f'{label:12} lists {right} right, {len(kept)-right} wrong = {right/max(len(kept),1):.0%}; hides {total-right} of {total} right')

def main():
    args=sys.argv[1:]
    show='--show' in args
    if show: args.remove('--show')
    without=set()
    while '--without' in args:
        at=args.index('--without'); without.add(args[at+1]); del args[at:at+2]
    here=os.path.dirname(os.path.abspath(__file__))
    clones=os.path.expanduser(os.environ['LYREBIRD_CORPUS_DIR'])
    with open(os.path.join(here,'corpus.json')) as corpus:
        projects=[p for p in json.load(corpus) if not args or p['set'] in args]
    with open(os.path.join(here,'verdicts.tsv')) as verdicts:
        rows=[line.split('\t') for line in verdicts.read().split('\n')[1:] if line]
    results=[]
    for project in projects:
        app=project['name']; root=os.path.join(clones,app)
        items=sorted({(r[2],r[3],r[4]) for r in rows if r[0]==app})
        if not items or not os.path.isfile(os.path.join(root,'composer.json')) or not os.path.isdir(vendor_folder(root)): continue
        got=evaluate(root,app,items); results+=got
        print(f'-- {app}: {len(got)} items'); score(got,ALL-without,'design')
    print('== total')
    score(results,set(),'no rules'); score(results,REPO_ONLY-without,'repo only'); score(results,ALL-without,'design')
    if show:
        for r in results:
            if (r[3]=='wrong')!=bool(r[4]&(ALL-without)): print(r[3],'|',r[0],'|',r[2],'|',r[1],'|',','.join(sorted(r[4])))

if __name__=='__main__':
    main()
