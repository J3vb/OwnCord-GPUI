# Draws assets/oc-logo.png: the OwnCord "OC" monogram with the current
# client's four-stop gradient (J3vb/OwnCord Client/src/features/connection/ocLogo.ts),
# set in Inter Black (SIL OFL 1.1) at 4x. Needs Pillow and Inter.
# Run: python3 -I app/owncord-ui/assets/make-oc-logo.py
from PIL import Image, ImageDraw, ImageFont
S=4
W,H=120*S,70*S
font=ImageFont.truetype("/usr/share/fonts/opentype/inter/Inter-Black.otf",68*S)
mask=Image.new("L",(W,H),0); d=ImageDraw.Draw(mask)
# draw O and C with -4 letter spacing, centred at x=60, baseline 56
wO=d.textlength("O",font=font); wC=d.textlength("C",font=font)
total=wO+wC-4*S
x=(W-total)/2
asc,_=font.getmetrics()
y=56*S-asc
d.text((x,y),"O",font=font,fill=255)
d.text((x+wO-4*S,y),"C",font=font,fill=255)
stops=[(0,(0xf9,0x73,0x16)),(0.30,(0xec,0x48,0x99)),(0.65,(0x8b,0x5c,0xf6)),(1.0,(0x06,0xb6,0xd4))]
def col(t):
    for (a,ca),(b,cb) in zip(stops,stops[1:]):
        if a<=t<=b:
            f=(t-a)/(b-a); return tuple(round(ca[i]+(cb[i]-ca[i])*f) for i in range(3))
    return stops[-1][1]
bx0,_,bx1,_=mask.getbbox()
grad=Image.new("RGB",(W,H))
gp=grad.load()
for i in range(W):
    c=col(min(1,max(0,(i-bx0)/(bx1-1-bx0))))
    for j in range(H): gp[i,j]=c
out=grad.convert("RGBA"); out.putalpha(mask)
bbox=mask.getbbox(); pad=2*S
out=out.crop((bbox[0]-pad,bbox[1]-pad,bbox[2]+pad,bbox[3]+pad)); print(out.size)
out.save(__import__("os").path.join(__import__("os").path.dirname(__file__), "oc-logo.png"),optimize=True)
