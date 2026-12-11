import sys
from PIL import Image, ImageDraw, ImageFilter
S=2  # supersample
N=1024*S
def hx(h,a=255): h=h.lstrip('#'); return (int(h[0:2],16),int(h[2:4],16),int(h[4:6],16),a)
img=Image.new('RGBA',(N,N),(0,0,0,0))
# Big Sur grid: 824px body centred, ~185px corner radius
x0,y0,x1,y1=[v*S for v in (100,100,924,924)]
r=185*S
# shadow
sh=Image.new('RGBA',(N,N),(0,0,0,0))
ImageDraw.Draw(sh).rounded_rectangle((x0,y0+12*S,x1,y1+12*S),r,fill=(0,0,0,110))
sh=sh.filter(ImageFilter.GaussianBlur(22*S))
img.alpha_composite(sh)
# body gradient
grad=Image.new('RGBA',(N,N))
top,bot=hx('#3a3935'),hx('#1d1c1a')
gd=ImageDraw.Draw(grad)
for y in range(N):
    t=min(max((y-y0)/(y1-y0),0),1)
    gd.line([(0,y),(N,y)],fill=tuple(int(top[i]+(bot[i]-top[i])*t) for i in range(4)))
mask=Image.new('L',(N,N),0)
ImageDraw.Draw(mask).rounded_rectangle((x0,y0,x1,y1),r,fill=255)
img.paste(grad,(0,0),mask)
d=ImageDraw.Draw(img)
# hairline rim
d.rounded_rectangle((x0,y0,x1,y1),r,outline=(255,255,255,28),width=3*S)
# code lines
H=54; G=46; DX=37; DY=30
def bar(x,y,w,c):
    x+=DX; y+=DY
    d.rounded_rectangle((x*S,y*S,(x+w)*S,(y+H)*S),H*S//2,fill=c)
y=300
bar(250,y,170,hx('#e58a67')); bar(450,y,250,hx('#aac7ec'))
y+=H+G
bar(330,y,130,hx('#e2c686')); bar(490,y,200,hx('#e8e4dd',200))
y+=H+G
bar(330,y,300,hx('#8fc49d'))
y+=H+G
bar(250,y,90,hx('#e8e4dd',140))
# block cursor
d.rounded_rectangle(((372+DX)*S,(y+DY-14)*S,(400+DX)*S,(y+DY+H+14)*S),6*S,fill=hx('#e58a67'))
img=img.resize((1024,1024),Image.LANCZOS)
out=sys.argv[1]
img.save(out+'/icon-1024.png')
img.resize((512,512),Image.LANCZOS).save(out+'/icon-512.png')
img.save(out+'/Slate.icns',sizes=[(16,16),(32,32),(64,64),(128,128),(256,256),(512,512),(1024,1024)])
