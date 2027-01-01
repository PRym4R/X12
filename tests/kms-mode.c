/* Exercise mode replacement against real inactive DRM buffers. The connector,
 * ownership and CRTC are local test doubles. Never request master or modeset. */
#include <assert.h>
#include <poll.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <errno.h>
#include <xf86drm.h>
#include <xf86drmMode.h>

#ifdef TEST_GPU_MIRROR
#include "../crates/server/src/compositor.c"
#include <linux/dma-buf.h>

/* Inject only the second registration failure. All other framebuffer
 * registrations and removals go through the real DRM descriptor. */
static int fail_registration;
static int register_page(int fd, uint32_t w, uint32_t h, uint32_t format,
                         const uint32_t *handles, const uint32_t *pitches,
                         const uint32_t *offsets, uint32_t *fb, uint32_t flags) {
    if (fail_registration && !--fail_registration) { errno=EINVAL; return -1; }
    return drmModeAddFB2(fd,w,h,format,handles,pitches,offsets,fb,flags);
}
#define drmModeAddFB2 register_page
#endif

static drmModeModeInfo modes[] = {
    {.hdisplay=1366,.vdisplay=768}, {.hdisplay=800,.vdisplay=600},
    {.hdisplay=640,.vdisplay=480,.flags=DRM_MODE_FLAG_INTERLACE}
};
static drmModeCrtc current = {.crtc_id=2,.buffer_id=99,.mode_valid=1};
static drmModeCrtc other = {.crtc_id=6,.buffer_id=98,.mode_valid=1};
static int reject, commits, paired;
static drmModeCrtc *controller(uint32_t id) {
    assert(id==2 || (paired && id==6));
    return id==2 ? &current : &other;
}
enum fault { NONE, WRONG_FB, WRONG_SIZE, WRONG_ORIGIN, UNREADABLE };
static enum fault fault;
static int fault_commit;
static uint32_t connectors[] = {1,4};
static drmModeRes resources = {.count_connectors=1,.connectors=connectors};
static drmModeConnector panel = {.connector_id=1,.encoder_id=3,
    .connection=DRM_MODE_CONNECTED,.count_modes=3,.modes=modes};
static drmModeConnector extra = {.connector_id=4,.connection=DRM_MODE_CONNECTED};
static drmModeEncoder first = {.crtc_id=2};
static drmModeEncoder second = {.crtc_id=6};

static drmModeCrtc *read_crtc(uint32_t id) {
    drmModeCrtc *copy = malloc(sizeof current);
    assert(copy);
    *copy = *controller(id);
    if (commits == fault_commit) {
        fault_commit = -1;  /* Inject only on this read. */
        switch (fault) {
        case WRONG_FB: copy->buffer_id++; break;
        case WRONG_SIZE: copy->mode.vdisplay++; break;
        case WRONG_ORIGIN: copy->x++; break;
        case UNREADABLE: free(copy); return NULL;
        case NONE: break;
        }
    }
    return copy;
}

static int commit(uint32_t id, uint32_t fb, uint32_t x, uint32_t y, const drmModeModeInfo *mode) {
    if (reject) { errno=EINVAL; return -1; }
    drmModeCrtc *c=controller(id);
    c->buffer_id=fb;
    c->x=x;
    c->y=y;
    c->mode_valid=mode != NULL;
    if (mode) c->mode=*mode;
    commits++;
    return 0;
}

#define drmIsMaster(fd) 1
#define drmSetMaster(fd) (-1)
static drmModeRes *test_resources(void) { return &resources; }
#define drmModeGetResources(fd) test_resources()
#define drmModeGetConnector(fd,id) ((id)==1 ? &panel : &extra)
#define drmModeGetConnectorCurrent(fd,id) drmModeGetConnector(fd,id)
#define drmModeGetEncoder(fd,id) ((void)(fd), (id)==3 ? &first : (id)==5 ? &second : NULL)
#define drmModeGetCrtc(fd,id) read_crtc(id)
#define drmModeFreeCrtc(c) free(c)
#define drmModeSetCrtc(fd,id,fb,x,y,conn,count,mode) (\
    assert(!(count) || *(uint32_t *)(conn)==((id)==2 ? 1u : 4u)), commit(id,fb,x,y,mode))
#define drmModeFreeResources(r) ((void)0)
#define drmModeFreeConnector(c) ((void)0)
#define drmModeFreeEncoder(e) ((void)0)
#define drmModeSetPlane(...) (-1)
static void *pending_flip;
static uint32_t fail_crtc, timeout_crtc, submitted_crtc;
static int test_flip(uint32_t id, uint32_t fb, void *data) {
    if (!paired || fail_crtc==id) { errno=ENODEV; return -1; }
    assert(!pending_flip);
    controller(id)->buffer_id=fb;
    submitted_crtc=id;
    pending_flip=data;
    return 0;
}
static int test_event(int fd, drmEventContext *events) {
    assert(pending_flip);
    events->page_flip_handler(fd,1,0,0,pending_flip);
    pending_flip=NULL;
    return 0;
}
#define drmModePageFlip(fd,id,fb,flags,data) test_flip(id,fb,data)
#define poll(p,n,timeout) (timeout_crtc==submitted_crtc ? 0 : ((p)->revents=POLLIN, 1))
#define drmHandleEvent(fd,events) test_event(fd,events)
#include "../crates/server/src/kms.c"

#ifdef TEST_GPU_MIRROR
static void gpu_pair(struct output *o, const char *node, int fd, uint32_t stride, int scaled) {
    int extended=o->extended;
    unsigned width=extended ? 1600 : 800;
    int render=open(node,O_RDWR|O_CLOEXEC);
    assert(render>=0);
    struct compositor *c=x12_comp_open(render);
    assert(c && x12_comp_enable_output(c,width,600,extended));
    if (scaled) {
        const uint32_t ratios[]={1,1,3,2};
        width=1333;
        assert(!x12_comp_layout(c,width,600,799,ratios));
        assert(x12_comp_layout(c,width,600,800,ratios));
    }
    struct output *m=o->secondary;
    const uint32_t rect[][4]={{0,0,width,600}};
    uint32_t *pixels=malloc(width*600*4);
    assert(pixels);
    struct layer layer={.w=width,.h=600,.pixels=pixels};
    uint32_t pitch=0;
    int dma=-1, right_fd=-1;
    for (unsigned frame=0;frame<3;frame++) {
        for (unsigned i=0;i<width*600;i++) pixels[i]=(i*53+frame*173)&0xffffff;
        assert(x12_comp_draw(c,rect,1,width*600,NULL,&layer,1));
        dma=x12_comp_export(c,&pitch,&right_fd);
        assert(dma>=0 && !x12_comp_fault(c));
        uint32_t left=current.buffer_id, right=other.buffer_id;
        if (!frame) {
            fail_registration=2;
            assert(x12_kms_present_pages(o,dma,right_fd,pitch,NULL)==EINVAL);
            assert(!o->queued && !m->queued && current.buffer_id==left && other.buffer_id==right);
            fail_crtc=2;
            assert(x12_kms_present_pages(o,dma,right_fd,pitch,NULL)==ENODEV);
            assert(!o->queued && !m->queued && current.buffer_id==left && other.buffer_id==right);
            fail_crtc=0;
        }
        assert(!x12_kms_present_pages(o,dma,right_fd,pitch,NULL));
        assert(o->direct && m->direct && o->direct!=m->direct);
        assert(current.buffer_id==o->direct && other.buffer_id==m->direct);
        assert(current.buffer_id!=left && other.buffer_id!=right);
        for (unsigned side=0;side<2;side++) {
            drmModeFB2 *fb=drmModeGetFB2(fd,side ? m->direct : o->direct);
            assert(fb && fb->width==800 && fb->height==600 && fb->pitches[0]==pitch);
            assert(!fb->offsets[0]);
            if (fb->handles[0]) drmCloseBufferHandle(fd,fb->handles[0]);
            drmModeFreeFB2(fb);
        }
        /* Independent pixel verification after both simulated completions. */
        assert((right_fd>=0)==extended);
        for (unsigned side=0;side<(extended ? 2u : 1u);side++) {
            int page=side ? right_fd : dma;
            size_t bytes=(size_t)pitch*600;
            unsigned char *map=mmap(NULL,bytes,PROT_READ,MAP_SHARED,page,0);
            assert(map!=MAP_FAILED);
            struct dma_buf_sync sync={.flags=DMA_BUF_SYNC_START|DMA_BUF_SYNC_READ};
            assert(!ioctl(page,DMA_BUF_IOCTL_SYNC,&sync));
            for (unsigned y=0;y<600;y++)
                for (unsigned x=0;x<800;x++) {
                    /* At 150%, each pair of logical pixels occupies 2+1 pixels. */
                    unsigned sx=scaled && side ? (x/3)*2+(x%3==2) : x;
                    unsigned sy=scaled && side ? (y/3)*2+(y%3==2) : y;
                    assert(((uint32_t *)(map+y*pitch))[x]==(pixels[sy*width+side*800+sx]|0xff000000));
                }
            sync.flags=DMA_BUF_SYNC_END|DMA_BUF_SYNC_READ;
            assert(!ioctl(page,DMA_BUF_IOCTL_SYNC,&sync));
            assert(!munmap(map,bytes));
        }
        close(dma);
        if (right_fd>=0) close(right_fd);
    }
    assert(x12_comp_draw(c,rect,1,width*600,NULL,&layer,1));
    dma=x12_comp_export(c,&pitch,&right_fd);
    assert(dma>=0);
    fail_crtc=6;
    uint32_t before=other.buffer_id;
    assert(x12_kms_present_pages(o,dma,right_fd,pitch,NULL)==EIO);
    assert(o->direct==current.buffer_id && m->direct==before && !m->queued);
    close(dma);
    if (right_fd>=0) close(right_fd);
    assert(!x12_kms_stop(o) && current.buffer_id==99 && other.buffer_id==98);
    /* A missing event after commit leaves the secondary page pinned.
     * No further submissions are legal before teardown. */
    uint32_t port=1;
    o=x12_kms_start(fd,800,600,&stride,&port);
    assert(o && !x12_kms_attach(o,4,stride,extended));
    m=o->secondary;
    fail_crtc=0;
    timeout_crtc=6;
    assert(x12_comp_draw(c,rect,1,width*600,NULL,&layer,1));
    dma=x12_comp_export(c,&pitch,&right_fd);
    assert(dma>=0);
    assert(x12_kms_present_pages(o,dma,right_fd,pitch,NULL)==EIO);
    assert(o->direct==current.buffer_id && o->direct && !o->pending);
    assert(m->pending && m->queued && m->queued==other.buffer_id);
    assert(x12_kms_present_pages(o,dma,right_fd,pitch,NULL)==EBUSY);
    close(dma);
    if (right_fd>=0) close(right_fd);
    assert(!x12_kms_stop(o) && current.buffer_id==99 && other.buffer_id==98);
    pending_flip=NULL;
    timeout_crtc=0;
    x12_comp_close(c);
    close(render);
    free(pixels);
    printf("PASS: GPU pair, 3 x %ux600 verified, simulated flips and failure paths\n",width);
}
#endif

int main(int argc, char **argv) {
#ifdef TEST_GPU_MIRROR
    assert(argc==3);
#else
    assert(argc==2);
#endif
    int fd=open(argv[1],O_RDWR|O_CLOEXEC);
    assert(fd>=0);
    current.mode=modes[0];
    current.x=8;
    current.y=4;
    uint32_t stride, port=0;
    struct output *o=x12_kms_start(fd,800,600,&stride,&port);
    assert(o && commits==1 && port==1);
    uint32_t id=current.buffer_id, pixel=0x137ba5;
    assert(!x12_kms_copy(o,0,(unsigned char *)&pixel,sizeof pixel));
    assert(x12_kms_resize(o,801,601,&stride)==EINVAL);
    assert(x12_kms_resize(o,640,480,&stride)==EINVAL);
    o->pending=1;
    assert(x12_kms_resize(o,1366,768,&stride)==EBUSY);
    o->pending=0;
    reject=1;
    assert(x12_kms_resize(o,1366,768,&stride)==EINVAL);
    assert(current.buffer_id==id && o->width==800 && commits==1);
    assert(*(uint32_t *)o->buffers[1].pixels==pixel);
    reject=0;
    assert(!x12_kms_resize(o,1366,768,&stride) && stride>=1366*4);
    assert(o->width==1366 && o->height==768 && o->saved->buffer_id==99);
    assert(!x12_kms_resize(o,800,600,&stride) && stride>=800*4);
    assert(o->width==800 && o->height==600);
    resources.count_connectors=2;
    assert(x12_kms_poll_output(o)==0 && o->other_outputs==1 && commits==3);
    resources.count_connectors=1;
    panel.connection=DRM_MODE_UNKNOWNCONNECTION;
    assert(x12_kms_poll_output(o)==0 && !o->other_outputs && commits==3);
    panel.connection=DRM_MODE_DISCONNECTED;
    /* Pre-commit failure between the last poll and a flip. */
    assert(x12_kms_flip(o)==ENODEV && !o->pending && o->active);
    o->pending=1;
    assert(x12_kms_poll_output(o)==-EBUSY && o->active);
    o->pending=0;
    reject=1;
    assert(x12_kms_poll_output(o)==-EINVAL && o->active && commits==3);
    reject=0;
    assert(x12_kms_poll_output(o)==1 && !o->active && !current.buffer_id);
    assert(x12_kms_poll_output(o)==1 && commits==4);
    assert(x12_kms_flip(o)==ENODEV);
    assert(x12_kms_resize(o,1366,768,&stride)==EBUSY);
    panel.connection=DRM_MODE_CONNECTED;
    panel.count_modes=1;
    assert(x12_kms_poll_output(o)==1 && commits==4);
    panel.count_modes=3;
    reject=1;
    assert(x12_kms_poll_output(o)==1 && !o->active);
    reject=0;
    assert(x12_kms_poll_output(o)==2 && o->active && commits==5);
    assert(x12_kms_poll_output(o)==0 && current.buffer_id==o->buffers[0].fb);
    assert(!x12_kms_stop(o));
    assert(current.buffer_id==99 && current.mode.hdisplay==1366 && commits==6);
    assert(current.x==8 && current.y==4);
    for (fault=WRONG_FB; fault<=UNREADABLE; fault++) {
        /* The new mode committed. A failed readback must abort the session
         * while retaining the original restoration target. */
        o=x12_kms_start(fd,800,600,&stride,&port);
        assert(o);
        fault_commit=commits+1;
        assert(x12_kms_resize(o,1366,768,&stride)==-EIO);
        assert(o->width==1366 && current.buffer_id==o->buffers[0].fb);
        assert(!x12_kms_stop(o));
        assert(current.buffer_id==99 && current.x==8 && current.y==4);
        /* A successful restore ioctl alone must not pass verification. */
        o=x12_kms_start(fd,800,600,&stride,&port);
        assert(o);
        fault_commit=commits+1;
        assert(x12_kms_stop(o)==EIO);
    }
    /* Two connected outputs. The requested port comes second in the list.
     * The commit double asserts that no call touches the other controller. */
    fault=NONE;
    resources.count_connectors=2;
    connectors[0]=4;
    connectors[1]=1;
    extra.encoder_id=5;
    extra.count_modes=3;
    extra.modes=modes;
    int before=commits;
    port=0;
    assert(!x12_kms_start(fd,800,600,&stride,&port) && errno==ENOTSUP && !port);
    port=88;
    assert(!x12_kms_start(fd,800,600,&stride,&port) && errno==ENODEV && port==88);
    port=1;
    panel.connection=DRM_MODE_DISCONNECTED;
    assert(!x12_kms_start(fd,800,600,&stride,&port) && errno==ENODEV && port==1);
    panel.connection=DRM_MODE_CONNECTED;
    extra.encoder_id=77;
    assert(!x12_kms_start(fd,800,600,&stride,&port) && errno==EBUSY);
    extra.encoder_id=5;
    second.crtc_id=2;
    assert(!x12_kms_start(fd,800,600,&stride,&port) && errno==EBUSY);
    assert(commits==before);
    second.crtc_id=6;
    o=x12_kms_start(fd,800,600,&stride,&port);
    assert(o && o->connector==1 && commits==before+1);
    second.crtc_id=2;
    assert(x12_kms_resize(o,1366,768,&stride)==EBUSY && commits==before+1);
    second.crtc_id=6;
    assert(!x12_kms_resize(o,1366,768,&stride));
    panel.connection=DRM_MODE_DISCONNECTED;
    assert(x12_kms_poll_output(o)==1 && commits==before+3);
    panel.connection=DRM_MODE_CONNECTED;
    second.crtc_id=2;
    assert(x12_kms_poll_output(o)==1 && commits==before+3);
    second.crtc_id=6;
    assert(x12_kms_poll_output(o)==2 && commits==before+4);
    assert(!x12_kms_stop(o) && current.buffer_id==99 && commits==before+5);
    puts("PASS: simulated dual connectors, explicit selection, clone rejection and reconnect");
    paired=1;
    other.mode=modes[0];
    o=x12_kms_start(fd,800,600,&stride,&port);
    assert(o);
    assert(x12_kms_attach(o,1,stride,0)==EINVAL);
    assert(x12_kms_attach(o,4,stride+4,0)==EIO && !o->secondary);
    assert(other.buffer_id==98 && current.buffer_id==o->buffers[0].fb);
    assert(!x12_kms_attach(o,4,stride,0));
    struct output *m=o->secondary;
    assert(m && m->connector==4 && m->saved->crtc_id==6);
    assert(x12_kms_resize(o,1366,768,&stride)==ENOTSUP);
    o->verify_flips=m->verify_flips=1;
    struct buffer *pages[]={&o->buffers[0],&o->buffers[1],&m->buffers[0],&m->buffers[1]};
    for (unsigned i=0;i<4;i++) {
        for (unsigned j=0;j<i;j++) {
            assert(pages[i]->fb!=pages[j]->fb && pages[i]->handle!=pages[j]->handle);
        }
        *(uint32_t *)pages[i]->pixels=i+1;
    }
    for (unsigned i=0;i<4;i++) assert(*(uint32_t *)pages[i]->pixels==i+1);
    m->pending=1;
    assert(x12_kms_copy(o,0,(unsigned char *)&pixel,4)==EBUSY);
    assert(*(uint32_t *)pages[1]->pixels==2);
    m->pending=0;
    for (int i=0;i<3;i++) {
        pixel++;
        assert(!x12_kms_copy(o,0,(unsigned char *)&pixel,4));
        assert(!x12_kms_flip(o));
        assert(o->front==1-i%2 && m->front==o->front);
        assert(*(uint32_t *)o->buffers[o->front].pixels==pixel);
        assert(*(uint32_t *)m->buffers[m->front].pixels==pixel);
    }
    fail_crtc=6;
    assert(x12_kms_flip(o)==ENODEV && o->front==0 && m->front==1);
    extra.connection=DRM_MODE_DISCONNECTED;
    assert(x12_kms_poll_output(o)==1 && o->active && !m->active);
    extra.connection=DRM_MODE_CONNECTED;
    fail_crtc=0;
    assert(x12_kms_poll_output(o)==2);
    assert(!x12_kms_stop(o) && current.buffer_id==99 && other.buffer_id==98);
    puts("PASS: four independent DRM pages, simulated paired flips, partial failure and restore");
    /* Packed 2732-wide rows split into two padded 1366-wide buffers.
     * Include a partial update that crosses the seam and a row boundary. */
    o=x12_kms_start(fd,1366,768,&stride,&port);
    assert(o && !x12_kms_attach(o,4,stride,1));
    m=o->secondary;
    size_t row=2732*4, size=row*768;
    unsigned char *wide=malloc(size);
    assert(wide);
    for (size_t i=0;i<size;i++) wide[i]=(i*17+i/31)&255;
    assert(!x12_kms_copy(o,0,wide,size));
    memset(wide+row/2-3,0xab,row+7);
    assert(!x12_kms_copy(o,row/2-3,wide+row/2-3,row+7));
    assert(x12_kms_copy(o,size-1,wide,2)==EOVERFLOW);
    assert(!x12_kms_flip(o));
    for (unsigned y=0;y<768;y++) {
        assert(!memcmp(o->buffers[o->front].pixels+y*stride,wide+y*row,row/2));
        assert(!memcmp(m->buffers[m->front].pixels+y*stride,wide+y*row+row/2,row/2));
    }
    /* Real DMA-BUF registration without GPU drawing. Use a separate
     * producer file so PRIME import cannot alias the scanout handles. */
    int producer=open(argv[1],O_RDWR|O_CLOEXEC);
    assert(producer>=0);
    uint32_t handles[2], pitch[2];
    int dma[2];
    for (unsigned side=0;side<2;side++) {
        uint64_t bytes;
        assert(!drmModeCreateDumbBuffer(producer,1366,768,32,0,&handles[side],&pitch[side],&bytes));
        assert(!drmPrimeHandleToFD(producer,handles[side],DRM_CLOEXEC|DRM_RDWR,&dma[side]));
    }
    assert(pitch[0]==pitch[1]);
    assert(x12_kms_prime_flip(o,dma[0],pitch[0])==EINVAL && !o->queued && !m->queued);
    assert(!x12_kms_present_pages(o,dma[0],dma[1],pitch[0],NULL));
    assert(o->direct && m->direct && o->direct!=m->direct);
    for (unsigned side=0;side<2;side++) {
        drmModeFB2 *fb=drmModeGetFB2(fd,side ? m->direct : o->direct);
        assert(fb && fb->width==1366 && fb->height==768 && fb->pitches[0]==pitch[side]);
        assert(!fb->offsets[0]);
        if (fb->handles[0]) drmCloseBufferHandle(fd,fb->handles[0]);
        drmModeFreeFB2(fb);
        close(dma[side]);
        assert(!drmModeDestroyDumbBuffer(producer,handles[side]));
    }
    close(producer);
    puts("PASS: extended DMA-BUF registration, verified two independent pages");
    free(wide);
    assert(!x12_kms_stop(o) && current.buffer_id==99 && other.buffer_id==98);
    puts("PASS: padded extended desktop and partial writes across seam");
#ifdef TEST_GPU_MIRROR
    o=x12_kms_start(fd,800,600,&stride,&port);
    assert(o && !x12_kms_attach(o,4,stride,0));
    o->verify_flips=o->secondary->verify_flips=1;
    gpu_pair(o,argv[2],fd,stride,0);
    o=x12_kms_start(fd,800,600,&stride,&port);
    assert(o && !x12_kms_attach(o,4,stride,1));
    o->verify_flips=o->secondary->verify_flips=1;
    gpu_pair(o,argv[2],fd,stride,0);
    o=x12_kms_start(fd,800,600,&stride,&port);
    assert(o && !x12_kms_attach(o,4,stride,1));
    o->verify_flips=o->secondary->verify_flips=1;
    gpu_pair(o,argv[2],fd,stride,1);
#endif
    close(fd);
    puts("PASS: inactive DRM pages, simulated rejection, resize, hotplug and restoration");
}
