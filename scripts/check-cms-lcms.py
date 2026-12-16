#!/usr/bin/env python3
"""Test-only ctypes oracle; never linked into the editor. Float comparison is SDR only."""
from pathlib import Path
import ctypes as c,collections,itertools,math,subprocess,json,hashlib,sys
import argparse, ctypes.util
parser=argparse.ArgumentParser(description="Independent local Little CMS SDR oracle; requires installed liblcms2")
parser.add_argument('--out',type=Path,required=True)
parser.add_argument('--native',type=Path,help='Prebuilt test probe, otherwise build with Cargo')
parser.add_argument('--lcms-library',default=ctypes.util.find_library('lcms2'))
parser.add_argument('--warm-u16',action='store_true',help='Exercise bulk 16-bit precomputed tone curves')
args=parser.parse_args()
repo=Path(__file__).resolve().parents[1]
root=args.out.resolve();root.mkdir(parents=True,exist_ok=True)
variant='native';native=args.native
if native is None:
 build=subprocess.run(['cargo','build','-p','imagenor-cms','--lib','--release','--locked','--offline','--config','profile.release.lto=false','--message-format=json'],cwd=repo,text=True,stdout=subprocess.PIPE,check=True)
 artifacts=[json.loads(line)for line in build.stdout.splitlines()if line.startswith('{')]
 library=next(Path(f)for a in artifacts if a.get('reason')=='compiler-artifact' and a.get('target',{}).get('name')=='imagenor_cms' for f in a['filenames'] if f.endswith('.rlib'))
 native=root/'lcms-native-probe'
 subprocess.run(['rustc','--edition','2024','--cfg','test','-C','opt-level=3','-L','dependency='+str(library.parent/'deps'),'--extern','imagenor_cms='+str(library),str(repo/'crates/cms/tests/support/lcms_probe.rs'),'-o',str(native)],check=True)
native=native.resolve()
data=root/'inputs.tsv';output=root/(variant+'.tsv');profiles=root/'profiles';profiles.mkdir(exist_ok=True)

names=['srgb','p3','adobe','prophoto','linear','rec2020','srgb2014','coated-v2','coated-v4','gracol','swop']
def nch(name):return 4 if name in ['coated-v2','coated-v4','gracol','swop']else 3
legacy=[[.2,.6,.8,.1],[.8,.15,.2,.3],[.15,.8,.3,.6],[.9,.85,.2,.05],[.4,.3,.8,.25],[.05,.1,.15,.7],[.75,.5,.25,.15],[.35,.4,.7,.1]]
def patches(n):
 out=[tuple(p[:n])for p in legacy];out += [tuple([i/32]*n)for i in range(33)];out+=list(itertools.product(([0,.01,.18,.5,1]if n==3 else[0,.5,1]),repeat=n))
 if n==4:
  for k in range(4):
   for i in range(33):p=[0.0]*4;p[k]=i/32;out.append(tuple(p))
 state=0x50434d53
 for _ in range(64):
  p=[]
  for _ in range(n):
   state^=(state<<13)&0xffffffff;state^=state>>17;state^=(state<<5)&0xffffffff;state&=0xffffffff;p.append((state&65535)/65535)
  out.append(tuple(p))
 return list(dict.fromkeys(out))
if not data.exists():
 with data.open('w')as f:
  for src,dst in itertools.permutations(names,2):
   for intent,bpc in itertools.product(range(4),range(2)):
    f.write(f'C|{src}|{dst}|{intent}|{bpc}\n')
    for patch in patches(nch(src)):
     f.write('F|'+','.join(format(v,'.9g')for v in (*patch,.375,.8125))+'\n')
     for bits in [8,16]:
      maximum=(1<<bits)-1;extras=[73,211]if bits==8 else[9029,57072]
      f.write(str(bits)+'|'+','.join(str(math.floor(v*maximum+.5))for v in patch)+','+','.join(map(str,extras))+'\n')
with data.open('r')as inp,output.open('w')as out:subprocess.run([str(native),str(profiles)]+(['--warm-u16'] if args.warm_u16 else []),stdin=inp,stdout=out,check=True)
lib=c.CDLL(args.lcms_library or 'liblcms2.dylib');lib.cmsGetEncodedCMMversion.restype=c.c_uint32
lib.cmsOpenProfileFromMem.argtypes=[c.c_void_p,c.c_uint32];lib.cmsOpenProfileFromMem.restype=c.c_void_p
lib.cmsCreateTransform.argtypes=[c.c_void_p,c.c_uint32,c.c_void_p,c.c_uint32,c.c_uint32,c.c_uint32];lib.cmsCreateTransform.restype=c.c_void_p
lib.cmsDoTransform.argtypes=[c.c_void_p,c.c_void_p,c.c_void_p,c.c_uint32];lib.cmsDeleteTransform.argtypes=[c.c_void_p];lib.cmsCloseProfile.argtypes=[c.c_void_p]
handles={};buffers=[]
for name in names:
 b=(profiles/(name+'.icc')).read_bytes();buf=c.create_string_buffer(b);buffers.append(buf);handles[name]=lib.cmsOpenProfileFromMem(buf,len(b));assert handles[name]
def fmt(n,kind):return ((1<<22)if kind=='F'else 0)|((4 if n==3 else 6)<<16)|(n<<3)|({'F':4,'8':1,'16':2}[kind])
rows=[];current=None;transforms={};stats={};golden=root/'golden.tsv';gf=golden.open('w');gf.write('# Little CMS '+str(lib.cmsGetEncodedCMMversion())+'; SDR; NOOPTIMIZE; normalized floats, CMYK API percent adapted by driver\n')
portable_pairs={('srgb','p3'),('p3','srgb'),('adobe','prophoto'),('prophoto','rec2020'),('linear','srgb'),('srgb2014','p3'),('p3','coated-v2'),('srgb','gracol'),('adobe','swop'),('gracol','p3'),('coated-v4','srgb'),('swop','gracol'),('gracol','coated-v2'),('coated-v2','coated-v4'),('rec2020','coated-v2'),('coated-v2','adobe'),('coated-v4','coated-v2')}
index=0
for line in output.open():
 fields=line.rstrip().split('|')
 if fields[0]=='C':
  for h in transforms.values():lib.cmsDeleteTransform(h)
  _,src,dst,intent,bpc=fields;n,m=nch(src),nch(dst);current=(src,dst,int(intent),int(bpc));transforms={};index=0
  for kind in ['F','8','16']:
   transforms[kind]=lib.cmsCreateTransform(handles[src],fmt(n,kind),handles[dst],fmt(m,kind),int(intent),0x100|(0x2000 if bpc=='1'else 0));assert transforms[kind],fields
  continue
 kind,ins,outs=fields;inp=list(map(float if kind=='F'else int,ins.split(',')));actual=list(map(float if kind=='F'else int,outs.split(',')));ct={'F':c.c_float,'8':c.c_ubyte,'16':c.c_ushort}[kind]
 values=[v*(100 if n==4 and kind=='F'else 1)for v in inp[:n]];a=(ct*n)(*values);result=(ct*m)();lib.cmsDoTransform(transforms[kind],a,result,1)
 expected=[v/(100 if m==4 and kind=='F'else 1)for v in result]
 assert all(math.isfinite(v) for v in actual + expected), (current,kind,'non-finite result')
 assert actual[m:]==inp[n:],(current,kind,'extra-channel mismatch')
 scale=255 if kind=='F'else (1 if kind=='8'else 1/257)
 raw_error=max(abs(x-y)*scale for x,y in zip(actual[:m],expected));compare=lambda v:max(0.,min(1.,v)) if kind=='F'else v
 error=max(abs(compare(x)-compare(y))*scale for x,y in zip(actual[:m],expected));key=(*current,kind)
 s=stats.setdefault(key,{'samples':0,'sum_error':0.,'max_error_8bit':0.,'max_unbounded_error_8bit':0.,'worst':None});s['samples']+=1;s['sum_error']+=error;s['max_unbounded_error_8bit']=max(s['max_unbounded_error_8bit'],raw_error)
 if error>s['max_error_8bit']:s['max_error_8bit']=error;s['worst']={'input':inp[:n],'native':actual[:m],'lcms':expected}
 # The portable table keeps original colors and a subset of the neutral ramp; live tests use every generated patch.
 if (src,dst)in portable_pairs and (index//3<24 or all(v in (0, .5, 1) for v in [x / (1 if kind=="F" else (255 if kind=="8" else 65535)) for x in inp[:n]])):
  gf.write('|'.join([src,dst,intent,bpc,kind,ins,','.join(format(v,'.9g')if kind=='F'else str(v)for v in expected)])+'\n')
 index+=1
for h in transforms.values():lib.cmsDeleteTransform(h)
for h in handles.values():lib.cmsCloseProfile(h)
gf.close();report={'library':args.lcms_library,'version':lib.cmsGetEncodedCMMversion(),'flags':'NOOPTIMIZE plus requested BPC; v4 perceptual mapping remains mandatory','normalization':'RGB floats 0..1; CMYK floats passed as percent and normalized back; SDR float errors compare both outputs clipped to [0,1]; raw unbounded float errors also recorded. Integer formats use code values.','profile_hashes':{name:hashlib.sha256((profiles/(name+'.icc')).read_bytes()).hexdigest()for name in names},'cases':[]}
for key,value in stats.items():
 src,dst,intent,bpc,kind=key;value['mean_error_8bit']=value.pop('sum_error')/value['samples'];report['cases'].append({'source':src,'destination':dst,'intent':intent,'bpc':bool(bpc),'storage':kind,**value})
report['sample_conversions']=sum(s['samples']for s in stats.values());report['max_by_storage']={kind:max(s['max_error_8bit']for k,s in stats.items()if k[-1]==kind)for kind in ['F','8','16']};report['worst_cases']=sorted(report['cases'],key=lambda c:c['max_error_8bit'],reverse=True)[:10]
(root/(variant+'-report.json')).write_text(json.dumps(report,indent=2)+'\n');print(json.dumps({k:report[k]for k in ['sample_conversions','max_by_storage']},indent=2));print([(x['source'],x['destination'],x['intent'],x['bpc'],x['storage'],x['max_error_8bit'])for x in report['worst_cases']])

assert all(v <= 2.0 + 1e-5 for v in report['max_by_storage'].values()), report['max_by_storage']
# Inputs and native output are reproducible; retain compact evidence and independent golden values.
data.unlink();output.unlink()
