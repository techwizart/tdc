"""Offline extraction. No imports from the target package."""
import ast,collections as C,json,re,sys,pathlib
P=pathlib.Path
def read(p):return ast.parse(p.read_text(encoding='utf-8-sig'))
def fields(c):
 out={}
 for line in c.body:
    if isinstance(line,ast.AnnAssign):
        out[line.target.id]=dict(type=ast.unparse(line.annotation),line=line.lineno)
 return out
def extract(root,helpfile=None):
 types={c.name:ast.unparse(c.bases[0]) for c in read(root/'parTypes.py').body if isinstance(c,ast.ClassDef)}
 ops={};duplicates=[];special=[]
 for file in sorted((root/'ops').glob('*/*.py')):
    family=file.parent.name.upper()[:-1]
    for c in read(file).body:
        if not isinstance(c,ast.ClassDef) or c.name in ['CHOP','SOP','TOP','POP','DAT','COMP','ObjectCOMP','PanelCOMP','MAT']:continue
        nested={a.name:a for a in c.body if isinstance(a,ast.ClassDef)}
        defs=fields(c)
        def get(k):
            cls=nested.get(defs.get(k,{}).get('type'))
            return fields(cls) if cls else {}
        params=get('par');groups=get('parGroup')
        for sub in nested.values():
            names=[]
            for item in sub.body:
                if isinstance(item,ast.AnnAssign):names.append(item.target.id)
                elif isinstance(item,ast.Expr) and isinstance(item.value,ast.Constant) and isinstance(item.value.value,str):
                    page=re.search(r'Parameter Page: ([^\n]+)',item.value.value)
                    for key in names:
                        dest=params if sub.name.endswith('Pars') else groups
                        if key in dest and page:dest[key]['page']=page[1].strip()
                    names=[]
        for name,x in params.items():
            x['style']=x['type'][3:] if x['type'] in types else None
        lines=C.defaultdict(list)
        for name,x in params.items():lines[x['line']].append(name)
        if len(groups)==len(lines):
            for (name,x),members in zip(groups.items(),lines.values()):
                if all(name in k and params[k].get('page')==x.get('page') for k in members):
                    x['members']=members
                    x['inferred_from']='declaration_order_line_page_name'

        if c.name in ops:duplicates.append(c.name)
        ops[c.name]=dict(family=family,parent=ast.unparse(c.bases[0]),file=str(file.relative_to(root)),params=params,groups=groups,ports=None)
 assert not duplicates,duplicates
 helpops={k:v for family in json.loads(helpfile.read_text(encoding='utf-8-sig'))['help'].values() for k,v in family.items() if k} if helpfile else {}
 stats={};styles=C.Counter();fallback=C.Counter();mismatch=C.Counter();unknown=C.Counter()
 for name,op in ops.items():
    pars=op['params'];groups=op['groups'];h=helpops.get(name,{}).get('parameters',{})
    row=stats.setdefault(op['family'],C.Counter())
    row.update(ops=1,help=int(name in helpops),params=len(pars),groups=len(groups),help_groups=len(set(groups)&set(h)),empty=int(not pars),mapped_groups=sum("members" in x for x in groups.values()),fully_specialized=int(bool(pars) and all(x["style"] for x in pars.values())))
    for key,x in pars.items():
        style=x['style'];t=h.get(key,{}).get('parType')
        styles[x['type']]+=1
        if t:x['help_style']=t
        if style and t and style!=t:mismatch[style+' vs '+t]+=1
        if not style:
            unknown[x['type']]+=1
            if t:fallback[t]+=1
        row.update(specialized=int(bool(style)),with_page=int('page' in x),with_help_fallback=int(bool(style or t)),menu=int(style in ('Menu','StrMenu')),seq=int(style=='Sequence'))
    for key,x in groups.items():
        if key in h:x['help_style']=h[key]['parType']
 report=dict(families=stats,total=sum(stats.values(),C.Counter()),types=styles,unresolved=unknown,help_fallback=fallback,style_mismatch=mismatch,help_count=len(helpops),tdi_only=sorted(ops.keys()-helpops.keys()),help_only=sorted(helpops.keys()-ops.keys()))
 return dict(operators=ops,types=types,unknown_metadata=['parameter_defaults','numeric_limits','enum_items','port_constraints','availability','cook_semantics']),report
if __name__=='__main__':
 schema,report=extract(P(sys.argv[1]),P(sys.argv[2]) if len(sys.argv)>2 else None)
 for name,content in [('schema',schema),('report',report)]:P(name+'.json').write_text(json.dumps(content,indent=2))
 print(json.dumps(report,indent=1))
