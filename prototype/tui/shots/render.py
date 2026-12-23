"""Turns captured terminal screens (tmux capture-pane -e) into one picture.
usage: render.py OUT.svg COLUMNS SCREEN...   (SCREEN.light draws it on white)"""
import re, html, sys
def col(n):
    n=int(n)
    if n>=232: v=8+(n-232)*10; return f'rgb({v},{v},{v})'
    n-=16; l=[0,95,135,175,215,255]; return f'rgb({l[n//36]},{l[n//6%6]},{l[n%6]})'
CW,LH=8.4,18
def pane(t,x0,y0,dark):
    FG,BG=('#d8d8d8','#1c1c1e') if dark else ('#222','#ffffff')
    lines=t.rstrip('\n').split('\n'); w=max(len(re.sub(r'\x1b\[[0-9;]*m','',l)) for l in lines)
    W,H=w*CW+28,len(lines)*LH+24
    out=[f'<rect x="{x0}" y="{y0}" width="{W}" height="{H}" rx="8" fill="{BG}"/>']
    st={}
    for r,l in enumerate(lines):
        c0=0
        for part in re.split(r'(\x1b\[[0-9;]*m)',l):
            m=re.match(r'\x1b\[([0-9;]*)m',part)
            if m:
                c=[x or '0' for x in m[1].split(';')]; i=0
                while i<len(c):
                    x=c[i]
                    if x=='0': st={}
                    elif x=='1': st['b']=1
                    elif x=='2': st['d']=1
                    elif x=='7': st['r']=1
                    elif x=='22': st.pop('b',0); st.pop('d',0)
                    elif x=='27': st.pop('r',0)
                    elif x=='39': st.pop('c',0)
                    elif x=='49': st.pop('g',0)
                    elif x=='3': st['i']=1
                    elif x=='4': st['u']=1
                    elif x=='23': st.pop('i',0)
                    elif x=='24': st.pop('u',0)
                    elif x=='48' and c[i+1]=='5': st['g']=col(c[i+2]); i+=2
                    elif x=='38' and c[i+1]=='5': st['c']=col(c[i+2]); i+=2
                    elif 30<=int(x)<=37: st['c']=['#000','#e05252','#4fb061','#aa0','#44c','#a4a','#0aa','#ccc'][int(x)-30]
                    i+=1
            elif part:
                fg=st.get('c',FG); x,y=x0+14+c0*CW,y0+12+r*LH
                if set(part)<=set(' ▀▄█') and part.strip():
                    # Pixels: drawn as such, whatever the font would make of them.
                    for k,ch in enumerate(part):
                        X=x+k*CW
                        if st.get('g'): out.append(f'<rect x="{X}" y="{y}" width="{CW+.4}" height="{LH+.4}" fill="{st["g"]}"/>')
                        if ch in '▀█': out.append(f'<rect x="{X}" y="{y}" width="{CW+.4}" height="{LH/2+.4}" fill="{fg}"/>')
                        if ch in '▄█': out.append(f'<rect x="{X}" y="{y+LH/2}" width="{CW+.4}" height="{LH/2+.4}" fill="{fg}"/>')
                    c0+=len(part); continue
                if st.get('u') and not st.get('r'): out.append(f'<rect x="{x}" y="{y+15.5}" width="{len(part)*CW}" height="1" fill="{fg}" opacity=".6"/>')
                if st.get('r'): out.append(f'<rect x="{x}" y="{y}" width="{len(part)*CW}" height="{LH}" fill="{fg}"/>'); fg=BG
                if part.strip(): out.append(f'<text x="{x}" y="{y+13.5}" fill="{fg}" textLength="{len(part)*CW}" {"font-weight=%sbold%s"%(chr(34),chr(34)) if st.get("b") else ""} {"opacity=%s.55%s"%(chr(34),chr(34)) if st.get("d") else ""} {"font-style=%sitalic%s"%(chr(34),chr(34)) if st.get("i") else ""} xml:space="preserve">{html.escape(part)}</text>')
                c0+=len(part)
    return out,W,H
cols=int(sys.argv[2]); x=y=12; rowh=0; tot=0; body=[]
for i,p in enumerate(sys.argv[3:]):
    dark=not p.endswith('.light'); p=p.removesuffix('.light')
    o,W,H=pane(open(p).read(),x,y,dark); body+=o; rowh=max(rowh,H); tot=max(tot,x+W+12); x+=W+12
    if (i+1)%cols==0: x=12; y+=rowh+12; rowh=0
H=y+rowh+12
open(sys.argv[1],'w').write(f'<svg xmlns="http://www.w3.org/2000/svg" width="{tot}" height="{H}" viewBox="0 0 {tot} {H}" font-family="Menlo, monospace" font-size="13.9"><rect width="100%" height="100%" fill="#777"/>{"".join(body)}</svg>')
