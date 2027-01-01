import csv,sys,collections
K=['ground','proof','search','wet_ground','carved_ground','plants','formations','water','beside','rest','replant']
def load(f):
    d=collections.defaultdict(list)
    for r in csv.DictReader(open(f)):
        d[r['place'],r['setting']].append({k:(float(v) if k not in('place','plant_depth','setting') else v) for k,v in r.items()})
    return d
for f in sys.argv[1:]:
    d=load(f); print('\n==',f)
    print('%-7s%-6s%9s%6s | skin share: %6s %6s %6s | upper %6s %6s %6s'%('place','set','cpu_s','past','cpu','gpuL0','gpuAll','cpu','gpuL0','gpuAll'))
    for (p,s),rows in d.items():
        T=sum(r['cpu_s'] for r in rows); P=sum(r['cpu_past_s'] for r in rows)
        out=[];up=[]
        for g in ('cpu','l0','all'):
            # GPU takes the plain ground fill and its proof; 
            hit=lambda r: g=='all' or (g=='l0' and r['level']==0)
            t=T-sum(r['ground_s']+r['proof_s'] for r in rows if hit(r))
            sv=sum(r['ground_past_s']+r['proof_past_s'] for r in rows if not hit(r))
            u=sv+sum(r[k+'_past_s'] for r in rows for k in ('search','wet_ground','carved_ground','beside','rest','replant'))
            out.append(100*sv/t);up.append(100*u/t)
        print('%-7s%-6s%9.0f%6.0f |             %6.0f %6.0f %6.0f |       %6.0f %6.0f %6.0f'%(p,s,T,100*P/T,*out,*up))
