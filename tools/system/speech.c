// SPDX-License-Identifier: AGPL-3.0-only
// Fixed QMI Voice v02 subscription. No dialing, modem settings, subscriber
// identifiers or raw responses on disk. Only a single active call is eligible.
#ifndef TEST
#include <libqmi-glib.h>
#endif
#include <sys/stat.h>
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
// The port is shared with ModemManager. Only register local notifications
// and read the current list on this client's CID, never claim the raw fd.
static QmiDevice *dev;
static QmiClient *client;
static struct view current;
static int pending;
static guint timer;
static void query(void);
static gboolean tick(gpointer unused) {
    (void)unused;
    timer=0;
    if (!pending) query();
    return G_SOURCE_REMOVE;
}
static void schedule(void) {
    if(timer) g_source_remove(timer);
    timer=g_timeout_add_seconds(current.id?2:30,tick,NULL);
}
static void consume(QmiMessage *m) {
    gsize len=0;
    const byte *raw=qmi_message_get_data(m,&len,NULL);
    if(!raw) return;
    int rc=update(&current,raw,len);
    if(rc<0) { memset(&current,0,sizeof current); unlink(CURRENT); }
    if(rc>0) {
        if(publish(&current)) exit(10);
        schedule();
    }
}
static void event(QmiDevice *d,QmiMessage *m,gpointer unused) {
    (void)d;(void)unused;
    if(qmi_message_get_service(m)!=QMI_SERVICE_VOICE) return;
    guint8 cid=qmi_message_get_client_id(m);
    if(cid==0xff || cid==qmi_client_get_cid(client)) consume(m);
}
static void reply(GObject *object,GAsyncResult *res,gpointer unused) {
    (void)object;(void)unused;
    QmiMessage *m=qmi_device_command_full_finish(dev,res,NULL);
    pending=0;
    if(!m) exit(6);
    guint16 len=0;
    const byte *result=qmi_message_get_raw_tlv(m,2,&len);
    if(!result || len!=4 || word(result)) exit(7);
    if(qmi_message_get_message_id(m)==3) {
        puts("Voice event subscription ready");fflush(stdout);query();
    } else {
        consume(m);
        if(!timer) schedule();
    }
    qmi_message_unref(m);
}
static void issue(int subscribe) {
    QmiMessage *m=qmi_message_new(QMI_SERVICE_VOICE,qmi_client_get_cid(client),
        qmi_client_get_next_transaction_id(client),subscribe?3:0x2f);
    if(subscribe) {
        const guint8 yes=1;
        if(!qmi_message_add_raw_tlv(m,0x13,&yes,1,NULL) ||
           !qmi_message_add_raw_tlv(m,0x15,&yes,1,NULL)) exit(5);
    }
    pending=1;
    qmi_device_command_full(dev,m,NULL,6,NULL,reply,NULL);
    qmi_message_unref(m);
}
static void query(void) { issue(0); }
static void allocated(GObject *obj,GAsyncResult *res,gpointer unused) {
    (void)obj;(void)unused;
    client=qmi_device_allocate_client_finish(dev,res,NULL);
    if(!client) exit(4);
    g_signal_connect(dev,QMI_DEVICE_SIGNAL_INDICATION,G_CALLBACK(event),NULL);
    issue(1);
}
static void opened(GObject *obj,GAsyncResult *res,gpointer unused) {
    (void)obj;(void)unused;
    if(!qmi_device_open_finish(dev,res,NULL)) exit(3);
    qmi_device_allocate_client(dev,QMI_SERVICE_VOICE,QMI_CID_NONE,6,NULL,allocated,NULL);
}
static void created(GObject *obj,GAsyncResult *res,gpointer unused) {
    (void)obj;(void)unused;
    dev=qmi_device_new_finish(res,NULL);
    if(!dev) exit(2);
    qmi_device_open(dev,QMI_DEVICE_OPEN_FLAGS_PROXY,6,NULL,opened,NULL);
}
int main(void) {
    umask(022);
    unlink(CURRENT);
    GFile *port=g_file_new_for_path("/dev/wwan0qmi0");
    qmi_device_new(port,NULL,created,NULL);
    g_object_unref(port);
    g_main_loop_run(g_main_loop_new(NULL,FALSE));
    return 0;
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
