"""Draws the Tornamesa logo: a gramophone as a glowing 3D wire mesh. Usage: logo.py <out.png> [size] [--small] [--plain]"""
import sys, math, numpy as np
from PIL import Image, ImageDraw, ImageFilter
args=[a for a in sys.argv[1:] if not a.startswith('--')]; small='--small' in sys.argv; plain='--plain' in sys.argv
S=2048; out=args[0]; size=int(args[1]) if len(args)>1 else 1024
def rot(ax,a):
    c,s=math.cos(a),math.sin(a)
    return np.array({'x':[[1,0,0],[0,c,-s],[0,s,c]],'y':[[c,0,s],[0,1,0],[-s,0,c]],'z':[[c,-s,0],[s,c,0],[0,0,1]]}[ax])
faces=[]  # (points Nx3, kind, t)
def surf(P,kind,T,close=True):
    n,m,_=P.shape
    for i in range(n-1):
        for j in range(m if close else m-1):
            k=(j+1)%m; faces.append((np.array([P[i,j],P[i,k],P[i+1,k],P[i+1,j]]),kind,T(i/(n-1),j/m)))
# y is up. Record lying flat, horn rising from behind it and opening to the viewer.
nr,na=(3,20) if small else (7,48)
R=1.18
def disc(r0,r1,y,n,kind):
    a=np.linspace(0,2*np.pi,na,endpoint=False); rr=np.linspace(r0,r1,n)
    surf(np.stack([[[r*math.cos(t),y,r*math.sin(t)] for t in a] for r in rr]),kind,lambda u,v:u)
disc(.30,R,0,nr,'record'); disc(0.0001,.30,.012,2,'label')
a=np.linspace(0,2*np.pi,na,endpoint=False)
surf(np.stack([[[R*math.cos(t),y,R*math.sin(t)] for t in a] for y in (0,-.10)]),'rim',lambda u,v:u)
# base: a low box
w,d,h0,h1=1.34,1.30,-.10,-.46; g=(4 if small else 9)
def quad(p,q,r,s,n,m,kind):
    p,q,r,s=map(np.array,(p,q,r,s)); U=np.linspace(0,1,n+1); V=np.linspace(0,1,m+1)
    surf(np.array([[ (1-u)*((1-v)*p+v*q)+u*((1-v)*s+v*r) for v in V] for u in U]),kind,lambda u,v:u,close=False)
quad([-w,h0,d],[w,h0,d],[w,h1,d],[-w,h1,d],2 if small else 3,g,'base')
quad([w,h0,d],[w,h0,-d],[w,h1,-d],[w,h1,d],2 if small else 3,g,'base')
quad([-w,h0,-d],[w,h0,-d],[w,h0,d],[-w,h0,d],1,1,'top')
# horn: centre line curves up from behind, radius grows like an exponential horn, petal edge
nh,nm=(7,14) if small else (17,36)
def centre(t):
    p0,p1,p2,p3=map(np.array,([.62,.05,-.42],[1.75,.55,-1.75],[1.02,2.75,-2.1],[-.12,1.98,.50]))
    return (1-t)**3*p0+3*(1-t)**2*t*p1+3*(1-t)*t*t*p2+t**3*p3
H=[]; X=None
for i in range(nh):
    t=(i/(nh-1))**.8; c=centre(t); tan=centre(min(t+.01,1))-centre(max(t-.01,0)); tan/=np.linalg.norm(tan)
    if X is None: X=np.cross([0,1,0.],tan)
    X=X-tan*(X@tan); X/=np.linalg.norm(X); Y=np.cross(tan,X)   # carried along, so the mesh never twists
    r=(.075 if small else .06)+1.16*(math.exp(3.9*t)-1)/(math.exp(3.9)-1)
    H.append([c+(X*math.cos(q)+Y*math.sin(q))*r*(1+(0 if small else .05)*(t**6)*math.cos(8*q)) for q in (2*np.pi*j/nm for j in range(nm))])
surf(np.array(H),'horn',lambda u,v:u)
V=rot('x',.36)@rot('y',-.42)
def proj(p):
    q=(V@(p-np.array([.12,.97,0])).T).T; z=9.0-q[:,2]; f=9.0/z
    return np.stack([S/2+q[:,0]*f*S*.194,S/2-q[:,1]*f*S*.194],1),q[:,2]
def mix(a,b,t): return tuple(int(a[i]+(b[i]-a[i])*max(0,min(1,t))) for i in range(3))
CY,BL,PK,WH=(64,224,255),(38,110,255),(255,70,170),(235,250,255)
img=Image.new('RGBA',(S,S),(0,0,0,0)); d=ImageDraw.Draw(img)
if not plain:
    m=Image.new('L',(S,S),0); ImageDraw.Draw(m).rounded_rectangle([S*.03]*2+[S*.97]*2,S*.21,fill=255)
    yy=np.linspace(0,1,S)[:,None]; bg=np.zeros((S,S,4),'u1'); a0,b0=np.array([22,26,38]),np.array([6,8,13])
    bg[...,:3]=(a0*(1-yy)+b0*yy)[:,None,:].repeat(S,1).reshape(S,S,3); bg[...,3]=np.array(m); img=Image.fromarray(bg); d=ImageDraw.Draw(img)
lines=Image.new('RGBA',(S,S),(0,0,0,0)); ld=ImageDraw.Draw(lines)
L=int(S*(.0085 if small else .0030)); solid=[]
for P,kind,t in faces:
    q,z=proj(P); solid.append((z.mean(),q,kind,t,P))
ORDER=dict(base=0,top=1,rim=2,record=3,label=4,horn=5); solid.sort(key=lambda f:(ORDER[f[2]],f[0]))
for z,q,kind,t,P in solid:
    pts=[tuple(p) for p in q]
    area=sum(q[i][0]*q[(i+1)%4][1]-q[(i+1)%4][0]*q[i][1] for i in range(4))
    if kind=='horn':
        inside=area>0; line=mix(BL,CY,t*1.1) if not inside else mix((120,40,150),PK,t*1.05) if t<.78 else mix(PK,(255,170,120),(t-.78)/.22)
        fill=mix((10,18,44),(16,46,92),t) if not inside else mix((14,6,26),(74,18,72),t)
    elif kind=='record': line=mix(BL,CY,t); fill=(8,12,24)
    elif kind=='label': line=PK; fill=(150,30,100)
    elif kind=='rim': line=CY; fill=(10,24,48)
    elif kind=='top': line=(30,70,150); fill=(9,14,30)
    else: line=mix(BL,(24,50,130),t); fill=(10,16,38)
    d.polygon(pts,fill=fill+(255,)); ld.polygon(pts,fill=(0,0,0,0)); ld.line(pts+[pts[0]],fill=line+(255,),width=L,joint='curve')
    d.line(pts+[pts[0]],fill=line+(255,),width=L,joint='curve')
glow=lines.filter(ImageFilter.GaussianBlur(S*.012)); ga=np.array(glow).astype('f4'); ga[...,3]*=.75
base=np.array(img).astype('f4'); al=ga[...,3:]/255; base[...,:3]=np.clip(base[...,:3]+ga[...,:3]*al*(base[...,3:]/255 if not plain else 1),0,255)
Image.fromarray(base.astype('u1')).resize((size,size),Image.LANCZOS).save(out)
