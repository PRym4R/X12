/* nexttiled and tile from dwm 6.5, see LICENSE. XWM5 adapter for X12. */
#include <arpa/inet.h>
#include <stdint.h>
#include <stdio.h>

typedef struct Client Client;
struct Client {
    Client *next;
    unsigned x, y, w, h, bw, isfloating;
};
typedef struct {
    Client *clients;
    unsigned wx, wy, ww, wh, nmaster;
    float mfact;
} Monitor;
#define MIN(a,b) ((a)<(b)?(a):(b))
#define HEIGHT(c) ((c)->h + 2*(c)->bw)
#define ISVISIBLE(c) (1)

static void resize(Client *c, unsigned x, unsigned y, unsigned w, unsigned h, int interactive)
{
    (void)interactive;
    c->x=x; c->y=y; c->w=w; c->h=h;
}

static Client *
nexttiled(Client *c)
{
	for (; c && (c->isfloating || !ISVISIBLE(c)); c = c->next);
	return c;
}

static void
tile(Monitor *m)
{
	unsigned int i, n, h, mw, my, ty;
	Client *c;

	for (n = 0, c = nexttiled(m->clients); c; c = nexttiled(c->next), n++);
	if (n == 0)
		return;

	if (n > m->nmaster)
		mw = m->nmaster ? m->ww * m->mfact : 0;
	else
		mw = m->ww;
	for (i = my = ty = 0, c = nexttiled(m->clients); c; c = nexttiled(c->next), i++)
		if (i < m->nmaster) {
			h = (m->wh - my) / (MIN(n, m->nmaster) - i);
			resize(c, m->wx, m->wy + my, mw - (2*c->bw), h - (2*c->bw), 0);
			if (my + HEIGHT(c) < m->wh)
				my += HEIGHT(c);
		} else {
			h = (m->wh - ty) / (n - i);
			resize(c, m->wx + mw, m->wy + ty, m->ww - mw - (2*c->bw), h - (2*c->bw), 0);
			if (ty + HEIGHT(c) < m->wh)
				ty += HEIGHT(c);
		}
}

int main(void)
{
    uint32_t msg[13];
    if (fwrite("XWM5",1,4,stdout)!=4 || fflush(stdout)) return 1;
    while (fread(msg,sizeof msg,1,stdin)==1) {
        unsigned op=ntohl(msg[0]), n=ntohl(msg[2]);
        if (op==6) {
            Client clients[128]={0};
            uint64_t ids[128];
            if (n>128 || fread(ids,8,n,stdin)!=n) return 2;
            for (unsigned i=1; i<n; i++) clients[i-1].next=&clients[i];
            Monitor m={clients,0,0,ntohl(msg[11]),ntohl(msg[12]),1,0.55f};
            tile(&m);
            if (fwrite(&msg[1],4,1,stdout)!=1) return 1;
            for (unsigned i=0; i<n; i++) {
                Client *c=&clients[i];
                uint32_t rect[]={htonl(c->x),htonl(c->y),htonl(c->w),htonl(c->h)};
                if (fwrite(rect,sizeof rect,1,stdout)!=1) return 1;
            }
        } else {
            if (op!=1 && op!=2) return 2;
            uint32_t reply[]={msg[1],htonl(op==1 ? 3 : 0),msg[4],msg[5]};
            if (fwrite(reply,sizeof reply,1,stdout)!=1) return 1;
        }
        if (fflush(stdout)) return 1;
    }
    return 0;
}
