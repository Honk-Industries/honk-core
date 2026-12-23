import sys, subprocess
C={'b':'#949494','d':'#767676','l':'#c6c6c6','k':'#d78700','K':'#af5f00','e':'#1c1c1c','s':'#af5faf','S':'#875f87','f':'#d78700','z':'#8a8a8a','w':'#eeeeee','h':'#d78700','n':'#4e4e4e','m':'#767676','o':'#af5f00','x':'#af875f','p':'#ff87af','R':'#ff5f00','U':'#00d7d7','X':'#875f00','y':'#875f5f','Y':'#3a3a3a','r':'#d70000','t':'#626262','B':'#1c1c1e','Z':'#303030','T':'#87afd7','V':'#afd7ff','i':'#af8787','H':'#d0d0d0','u':'#0087ff','c':'#af875f','C':'#875f5f'}
def parse(t):
    out={}; name=None
    for l in t.split('\n'):
        if l.startswith('@'): name=l[1:].strip(); out[name]=[]
        elif name and l.strip(): out[name].append(l)
    return out
def svg(fr,cols,path,z=9):
    names=list(fr); W=max(len(l) for f in fr.values() for l in f)+3; H=max(len(f) for f in fr.values())+3
    rows=(len(names)+cols-1)//cols; o=[]
    for half,bg,fg in ((0,'#1c1c1e','#aaa'),(1,'#ffffff','#555')):
        y0=half*rows*H*z; o.append(f'<rect y="{y0}" width="{cols*W*z}" height="{rows*H*z}" fill="{bg}"/>')
        for i,n in enumerate(names):
            x,y=(i%cols)*W*z,y0+(i//cols)*H*z
            o.append(f'<text x="{x+6}" y="{y+13}" font-size="12" fill="{fg}" font-family="Menlo">{n}</text>')
            for r,l in enumerate(fr[n]):
                for c,p in enumerate(l):
                    if p in C: o.append(f'<rect x="{x+(c+1)*z}" y="{y+(r+2)*z}" width="{z+.3}" height="{z+.3}" fill="{C[p]}"/>')
    open(path+'.svg','w').write(f'<svg xmlns="http://www.w3.org/2000/svg" width="{cols*W*z}" height="{2*rows*H*z}">{"".join(o)}</svg>')
    subprocess.run(['rsvg-convert',path+'.svg','-o',path+'.png'],check=True)
if __name__=='__main__': svg(parse(open(sys.argv[1]).read()),int(sys.argv[3]),sys.argv[2])
