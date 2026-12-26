// SPDX-License-Identifier: AGPL-3.0-only
// Fixed QMI Voice v02 subscription. No dialing, modem settings, subscriber
// identifiers or raw responses on disk. Only a single active call is eligible.
#include <linux/qrtr.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <unistd.h>
#include <time.h>
#include <stdlib.h>
#include <string.h>
#define CURRENT "/run/rustsimhub-speech/current"
typedef unsigned char byte;
struct view { unsigned id, mode, codec, state, direction; };
static unsigned word(const byte *p) { return p[0] | (p[1]<<8); }
static int update(struct view *v,const byte *b,size_t n) {
    if(n<7 || word(b+5)!=n-7) return -1;
    unsigned op=word(b+3);
    int response=op==0x2f && b[0]==2;
    int speech=op==0x53 && b[0]==4;
    if(!response && !speech && !(op==0x2e && b[0]==4)) return 0;
    unsigned id=0,codec=0,success=!response;
    struct view next={0};
    int found=0;
    for(size_t i=7;i<n;) {
        if(n-i<3) return -1;
        unsigned t=b[i],len=word(b+i+1);
        i+=3;
        if(len>n-i) return -1;
        const byte *p=b+i;
        if(speech) {
            if(t==0x13 && len==1) id=p[0];
            if(t==0x11 && len==4 && !p[1] && !p[2] && !p[3]) codec=p[0];
        } else if(response && t==2 && len==4) {
            success=!word(p);
        } else if(t==(response?0x10:1)) {
            if(found++) return -1;
            if(len==8 && p[0]==1 && p[1] && p[2]>=1 && p[2]<=6 && !p[6]) {
                next.id=p[1]; next.state=p[2]; next.direction=p[4]; next.mode=p[5];
                if(next.id==v->id && next.direction==v->direction && next.mode==v->mode) next.codec=v->codec;
            }
        }
        i+=len;
    }
    if(speech) {
        if(id && id==v->id) v->codec=codec;
        return 0; // wait for a fresh matching call list before publishing
    }
    *v=success?next:(struct view){0};
    return 1;
}
#ifndef TEST
static int publish(const struct view *v) {
    if(!v->id || v->state!=3) { unlink(CURRENT); return 0; }
    FILE *f=fopen(CURRENT ".next","w");
    if(!f) return -1;
    fprintf(f,"%ld %u %u %u\n",(long)time(NULL),v->direction,v->mode,v->codec);
    if(fclose(f)) return -1;
    return rename(CURRENT ".next",CURRENT);
}
int main(void) {
    umask(022);
    unlink(CURRENT);
    FILE *lookup=popen("/usr/bin/timeout 4 /usr/bin/qrtr-lookup","r");
    if(!lookup) return 1;
    char line[256];
    unsigned svc,version,instance,node,port,target=0;
    while(fgets(line,sizeof(line),lookup))
        if(sscanf(line,"%u %u %u %u %u",&svc,&version,&instance,&node,&port)==5 &&
           svc==9 && node==0 && !instance && port) target=port;
    if(pclose(lookup) || !target) return 2;
    int fd=socket(AF_QIPCRTR,SOCK_DGRAM,0);
    struct sockaddr_qrtr to={.sq_family=AF_QIPCRTR,.sq_node=0,.sq_port=target};
    if(fd<0 || connect(fd,(struct sockaddr*)&to,sizeof(to))) return 3;
    const byte subscribe[]={0,1,0,3,0,8,0,0x13,1,0,1,0x15,1,0,1};
    if(send(fd,subscribe,sizeof(subscribe),0)!=(ssize_t)sizeof(subscribe)) return 4;
    struct view v={0};
    struct pollfd po={fd,POLLIN,0};
    unsigned tx=1,missed=0;
    time_t due=0;
    for(;;) {
        time_t now=time(NULL);
        if(now>=due || due>now+30) {
            if(++missed>3) return 5;
            tx=tx>=65535?2:tx+1;
            byte ask[]={0,tx&255,tx>>8,0x2f,0,0,0};
            if(send(fd,ask,sizeof(ask),0)!=(ssize_t)sizeof(ask)) return 6;
            due=now+(v.id?2:30);
        }
        int rc=poll(&po,1,v.id?1000:3000);
        if(rc<0) return 7;
        if(!rc) continue;
        byte b[8192];
        struct sockaddr_qrtr from={0};
        socklen_t len=sizeof(from);
        ssize_t n=recvfrom(fd,b,sizeof(b),MSG_TRUNC,(struct sockaddr*)&from,&len);
        if(n<7 || n>(ssize_t)sizeof(b) || from.sq_node || from.sq_port!=target) return 8;
        if(b[0]==2 && word(b+3)==3 && (n<14 || b[7]!=2 || word(b+10))) return 9;
        if(b[0]==2 && word(b+3)==0x2f && word(b+1)!=tx) continue;
        int changed=update(&v,b,(size_t)n);
        if(changed<0) return 10;
        if(changed) {
            missed=0;
            if(publish(&v)) return 11;
            if(v.id && due>now+2) due=now+2;
        }
    }
}
#else
#include <assert.h>
int main(void) {
    struct view v={0};
    byte list[]={4,1,0,46,0,11,0,1,8,0,1,4,3,2,1,4,0,0};
    byte speech[]={4,2,0,83,0,11,0,17,4,0,7,0,0,0,19,1,0,3};
    assert(update(&v,list,sizeof list)==1 && v.id==4 && v.mode==4);
    assert(update(&v,speech,sizeof speech)==0 && !v.codec);
    speech[17]=4;
    assert(update(&v,speech,sizeof speech)==0 && v.codec==7);
    list[11]=5;
    assert(update(&v,list,sizeof list)==1 && !v.codec);
    list[10]=2;
    assert(update(&v,list,sizeof list)==1 && !v.id);
    for(size_t n=0;n<sizeof list;++n) assert(update(&v,list,n)==-1);
}
#endif
