import re,json,sys,collections as C
from pathlib import Path
from lxml import html
from patterns import patterns
from extract import extract
def save(f,x):Path(f).write_text(json.dumps(x,ensure_ascii=False,indent=1))
base,r=extract(Path(sys.argv[1]),Path(sys.argv[2]))
save('tdi_report.json',r)
s=base['operators']
hh={k:o.get('parameters',{}) for f in json.load(open(sys.argv[2],encoding='utf-8-sig'))['help'].values() for k,o in f.items()}
norm=lambda x:re.sub('[^a-z0-9]','',x.lower())
keys={norm(k):k for k in s}
pages={}
for path in sorted(Path(sys.argv[3]).rglob('*.htm')):
 if not re.search('_(CHOP|TOP|MAT|DAT|SOP|POP|COMP)$',path.stem):continue
 raw=path.read_text(encoding='utf8')
 a=re.search('PythonIcon.png.{0,350}?>([A-Za-z0-9_]+)_Class<',raw)
 byclass=keys.get(norm(a[1])) if a else None
 k=byclass or keys.get(norm(path.stem))
 if not k:continue
 if k in pages and (not byclass or norm(pages[k][0].stem)==norm(k)):continue
 pages[k]=(path,'class' if byclass else 'title')
rows=C.defaultdict(list)
def scan(k,n,x,src):
 pr=s[k]['params'].get(n,{})
 if pr.get('type') not in ('ParFloat','ParInt','ParToggle'):return
 x=' '.join(x.replace("'",'').split())
 for f,pat in patterns.items():
    for m in re.finditer(pat,x,re.I):
        rows[(f,n,m.groups(),x[max(0,m.start()-55):m.end()+55])].append([k,src])
for k,op in s.items():
 op['docs']=None
 for n,z in hh.get(k,{}).items():scan(k,n,z['summary'],'json')
 if k not in pages:continue
 path,method=pages[k];t=path.name
 redirect=re.search(r'REDIRECT <a href="\./([^"/]+\.htm)"',path.read_text())
 if redirect and (path.parent/redirect[1]).is_file():path=path.parent/redirect[1];method="redirect";t=path.name
 tree=html.fromstring(path.read_text())
 doc=op['docs']=dict(title=t,match=method,summary=bool(tree.xpath('//*[@id="Summary"]')),input_indices=[])
 for span in tree.xpath('//span[starts-with(@class,"parName")]'):
    m=re.match(r'Input (\d+):',span.text_content())
    if m:doc['input_indices'].append(int(m[1]))
 txt=' '.join(tree.text_content().split())
 x=re.search(r'(?i)up to (three|\d+) (?:possible |multi-channel )?input(?:s| CHOPs)\b',txt)
 if x:doc['max_inputs_hint']=3 if x[1].lower()=='three' else int(x[1])
 menus=C.defaultdict(list);defaults=C.defaultdict(set)
 for el in tree.xpath('//div[@id][code]'):
    n=el.get('id')
    if n not in op['params'] or el.find('code').text_content().strip()!=n:continue
    pr=op['params'][n]
    x=''.join(el.xpath('./text()|./*[not(self::div or self::ul or self::span or self::code[not(preceding-sibling::code)])]//text()'))
    scan(k,n,x,'html')
    if pr['type'] not in ('ParMenu','ParStrMenu'):continue
    items=[]
    for li in el.xpath('./div[starts-with(@id,"mw-customcollapsible-")]/ul/li[span and code]|./ul/li[span and code]'):
        val=li.find('code').text_content().strip()
        items.append(val)
        if '(default)' in li.text_content().lower():defaults[n].add(val)
    if items:menus[n].append(items)
 for n,choices in menus.items():
    pr=op['params'][n];it=choices[0]
    if n in it and len(set(it)&op['params'].keys())>1:pr['group_collision']=True;continue
    if len(set(map(tuple,choices)))>1 or '' in it or len(set(it))!=len(it):pr['menu_ambiguous']=True;continue
    pr['menu_hint']=dict(source=t,values=it,style=pr.get('help_style'))
    if len(defaults[n])==1:pr['default_hint']=dict(source=t,value=next(iter(defaults[n])),method='item_marker')
save('candidates.json',[[*key,ks] for key,ks in sorted(rows.items())])
save('raw.json',base)
print(len(pages),len(rows),[k for k,o in s.items() if (o['docs'] or {}).get('max_inputs_hint')])
import hashlib
approved=json.load(open('approved.json'))
for (f,n,v,x),ks in rows.items():
 for k,src in ks:
    if hashlib.sha256(x.encode()).hexdigest() not in approved.get(k+'.'+n,{}).get(f,[]):continue
    pr=s[k]['params'][n]
    def conv(z):
        if pr['type']=='ParToggle':return z.lower() in ['true','on']
        return float(z) if pr['type']=='ParFloat' else int(z)
    y=conv(v[0]) if f=='default' else list(map(conv,v))
    hint=pr.setdefault(f+'_hint',dict(value=y,sources=[],method='regex_reviewed'))
    assert hint['value']==y
    hint['sources'].append(src)
save('schema.json',dict(build=sys.argv[4] if len(sys.argv)>4 else '2025.33550 Windows',operators=s,types=base['types']))
