/* Private local demo protocol. RGB in low 24 bits, title action in high byte. */
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

static uint32_t button(unsigned x, unsigned y, unsigned height, unsigned restored) {
    if (x < 4) return 0xfbf0d9;
    unsigned n=(x-4)/16;
    int dx=abs((int)((x-4)%16)-8), dy=abs((int)y-(int)height/2);
    uint32_t colors[]={0xf26957,0xffbd48,0x45bd92};
    int icon=n==0 ? dx==dy && dx<=2 :
             n==1 ? dy==0 && dx<=3 :
             restored ? dx<=2 && dy<=2 : (dx>dy ? dx : dy)==3;
    uint32_t rgb=dx*dx+dy*dy>36 ? 0xfbf0d9 : icon ? 0x172437 : colors[n];
    return ((n+1)<<24)|rgb;
}

int main(void) {
    static uint32_t src[640*400], out[52*400];
    uint32_t msg[4];
    while (fread(msg,sizeof msg,1,stdin)==1) {
        unsigned w=msg[1], h=msg[2], count=0;
        if (msg[0]==3) {
            /* Action, signed deltas, flags (reserved, repeatable). */
            int32_t keys[256][4]={
                [1]={1,0,0,1}, [60]={2,0,0,1},
                [61]={3,-32,-20,1}, [62]={3,32,20,1},
                [103]={4,0,-10,2}, [105]={4,-10,0,2},
                [106]={4,10,0,2}, [108]={4,0,10,2},
                [67]={5}, [57]={6}, [63]={6}
            };
            /* Minimum width and height, resize grip, title and body press flags. */
            uint32_t geometry[]={120,80,12,7,3};
            uint32_t slots[13][2];
            for (unsigned i=0;i<13;i++) {
                slots[i][0]=48*i;
                slots[i][1]=400-30;
            }
            if (fwrite(keys,sizeof keys,1,stdout)!=1 ||
                fwrite(slots,sizeof slots,1,stdout)!=1 ||
                fwrite(geometry,sizeof geometry,1,stdout)!=1 || fflush(stdout)) return 1;
            continue;
        }
        if (msg[0]==4) {
            unsigned title=msg[3]&65535, flags=msg[3]>>16;
            uint32_t rect[16][5]={0};
            unsigned n=0;
#define RECT(x,y,a,b) do { uint32_t *r=rect[n++]; r[0]=(x); r[1]=(y); r[2]=(a); r[3]=(b); r[4]=0xffa537; } while(0)
            if (title) RECT(0,0,w,title<3 ? title : 3);
            if (flags==1) {
                RECT(0,0,w,1); RECT(0,h-1,w,1); RECT(0,0,1,h); RECT(w-1,0,1,h);
            } else if (flags==2 && w>=12 && h>=title+12) {
                for (unsigned size=4;size<=8;size+=4)
                    for (unsigned j=0;j<size;j++) RECT(w-1-size+j,h-2-j,1,1);
            }
#undef RECT
            if (fwrite(rect,sizeof rect,1,stdout)!=1 || fflush(stdout)) return 1;
            continue;
        }
        if (!w || !h || w>640 || h>400) return 2;
        if (msg[0]==1 && (w==36 || w==52)) {
            for (unsigned y=0;y<h;y++)
                for (unsigned x=0;x<w;x++)
                    out[count++]=button(x,y,h,msg[3]);
        } else if (msg[0]==2) {
            if (fread(src,4,w*h,stdin)!=w*h) return 2;
            for (unsigned y=0;y<30;y++)
                for (unsigned x=0;x<48;x++)
                    out[count++]=x<2 || x>=46 || y<2 || y>=28 ? 0xffb252 :
                        src[((y-2)*h/26)*w+(x-2)*w/44];
        } else return 2;
        if (fwrite(out,4,count,stdout)!=count || fflush(stdout)) return 1;
    }
    return 0;
}
