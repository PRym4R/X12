#include <linux/fb.h>
#include <sys/mount.h>
#include <sys/syscall.h>
#include <sys/ioctl.h>
#include <fcntl.h>
#include <unistd.h>
#include <stdio.h>
#include <stdlib.h>

static void module(const char *path) {
    int fd = open(path,O_RDONLY);
    if (fd < 0 || syscall(SYS_finit_module, fd, "", 0)) perror(path);
    if (fd >= 0) close(fd);
}

int main(void) {
    if (getpid()!=1) return 1;
    mount("devtmpfs","/dev","devtmpfs",0,NULL);
    int console=open("/dev/ttyS0",O_RDWR);
    dup2(console,0); dup2(console,1); dup2(console,2);
    if (getenv("x12editor")) module("/virtio_blk.ko");
    module("/evdev.ko");
    module("/psmouse.ko");
    sleep(1);
    int fd=open("/dev/fb0",O_RDWR);
    struct fb_var_screeninfo v;
    struct fb_fix_screeninfo f;
    if (ioctl(fd,FBIOGET_VSCREENINFO,&v)||ioctl(fd,FBIOGET_FSCREENINFO,&f)) {
        perror("framebuffer"); goto stop;
    }
    fprintf(stderr,"Framebuffer %ux%u %u bpp stride %u\n",v.xres,v.yres,v.bits_per_pixel,f.line_length);
    if (v.red.offset!=16 || v.green.offset!=8 || v.blue.offset!=0) goto stop;
    char args[96];
    snprintf(args,sizeof args,"%u,%u,%u,%u",v.xres,v.yres,v.bits_per_pixel,f.line_length);
    close(fd);
    execl("/server","server","--qemu-demo",args,NULL);
    perror("exec");
stop:
    for (;;) pause();
}

