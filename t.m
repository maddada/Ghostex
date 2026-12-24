// t <device name or -> : what hey_ghostex/listening.rs does: open, on "changed" close, wait 400 ms, open again. 8 s.
#import <Foundation/Foundation.h>
#import <AppKit/AppKit.h>
#include <stdatomic.h>
#include <math.h>
typedef void (*Cap)(void*, const int16_t*, size_t); typedef void (*Ev)(void*, int32_t);
int32_t GhostexVoiceAudioStart(int32_t, int32_t, const char*, Cap, Ev, void*, void**, char*, size_t);
void GhostexVoiceAudioStop(void*); size_t GhostexVoiceListeningInput(char*, size_t); size_t GhostexVoiceInputDevices(char*, size_t); int32_t GhostexVoiceMicrophoneStatus(void);
static _Atomic int changed, got; static _Atomic int loud; static double t0;
static double now(void){return [NSDate timeIntervalSinceReferenceDate];}
static void cap(void*c,const int16_t*s,size_t n){atomic_fetch_add(&got,(int)n);int m=0;for(size_t i=0;i<n;i++){int a=abs(s[i]);if(a>m)m=a;}if(m>atomic_load(&loud))atomic_store(&loud,m);}
static void ev(void*c,int32_t e){printf("%.3f   changed\n",now()-t0);fflush(stdout);atomic_store(&changed,1);}
int main(int argc,char**argv){@autoreleasepool{
 t0=now(); char b[4096]; GhostexVoiceInputDevices(b,sizeof b); printf("access %d (0 allowed, 1 refused, 2 not asked)\n%s",GhostexVoiceMicrophoneStatus(),b); fflush(stdout);
 if(GhostexVoiceMicrophoneStatus()!=0) return 3;
 if(argc>1&&!strcmp(argv[1],"?")){char n[512]={0};GhostexVoiceListeningInput(n,sizeof n);printf("listens with: %s\n",n);return 0;}
 const char*name=argc>1&&strcmp(argv[1],"-")?argv[1]:NULL; void*h=NULL; char err[512]={0}; int opens=0;
 while(now()-t0<8){ if(!h){atomic_store(&changed,0);atomic_store(&got,0);atomic_store(&loud,0);int r=GhostexVoiceAudioStart(0,0,name,cap,ev,NULL,&h,err,sizeof err);opens++;printf("%.3f open -> %d %s\n",now()-t0,r,err);fflush(stdout);if(r)break;}
  usleep(5000); if(atomic_load(&changed)){GhostexVoiceAudioStop(h);h=NULL;printf("%.3f close, %d samples, loudest %d\n",now()-t0,atomic_load(&got),atomic_load(&loud));usleep(400000);} }
 if(h){printf("%.3f end, %d samples, loudest %d\n",now()-t0,atomic_load(&got),atomic_load(&loud));GhostexVoiceAudioStop(h);} printf("opened %d times\n",opens);}}
