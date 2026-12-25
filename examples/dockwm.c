// XWM3 example. Place new windows flush right and dock on title clicks.
#include <arpa/inet.h>
#include <stdint.h>
#include <stdio.h>

int main(void) {
    if (fwrite("XWM3",1,4,stdout)!=4 || fflush(stdout)) return 1;
    uint32_t request[13];
    while (fread(request,sizeof request,1,stdin)==1) {
        uint32_t op=ntohl(request[0]), x=ntohl(request[4]), y=ntohl(request[5]);
        uint32_t width=ntohl(request[6]), screen=ntohl(request[11]);
        uint32_t local_x=ntohl(request[8]);
        if ((op==3 || op==4) && local_x>=4 && local_x<4+16*(op-1)) {
            uint32_t reply[]={request[1],htonl(8+(local_x-4)/16),0,0};
            if (fwrite(reply,sizeof reply,1,stdout)!=1 || fflush(stdout)) return 1;
            continue;
        }
        if (op==2) x=screen-width;
        else if (op!=1 && op!=3 && op!=4) return 2;
        else if (ntohl(request[9]) < ntohl(request[10]))
            x = x ? 0 : screen-width;
        uint32_t reply[]={request[1],htonl(op==2 ? 0 : 3),htonl(x),htonl(y)};
        if (fwrite(reply,sizeof reply,1,stdout)!=1 || fflush(stdout)) return 1;
    }
    return 0;
}
