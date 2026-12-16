#![cfg(test)]
//! Native half of the local Little CMS comparison. Profiles and buffers use owned generated
//! samples. This probe has no C dependency; the separate oracle driver calls Little CMS.
use imagenor_cms::{Builtin,Profile,Intent,Transform};
use std::{io::{BufRead,Write},path::Path};
fn profiles()->Vec<(&'static str,Profile)> {
 let mut out=vec![("srgb",Builtin::Srgb.profile().clone()),("p3",Builtin::DisplayP3.profile().clone()),("adobe",Builtin::AdobeRgbCompat.profile().clone()),("prophoto",Builtin::ProPhotoCompat.profile().clone()),("linear",Builtin::LinearSrgb.profile().clone()),("rec2020",Builtin::Rec2020.profile().clone()),("coated-v4",Builtin::CoatedCmyk.profile().clone())];
 let mut v2=Builtin::CoatedCmyk.profile().to_bytes().to_vec();v2[8]=2;v2[9]=0x10;out.push(("coated-v2",Profile::parse(&v2).unwrap()));
 for (id,key)in[("srgb2014","icc-srgb-2014"),("gracol","gracol-2013-crpc6"),("swop","swop-2013-c3-crpc5")] {let entry=imagenor_cms::bundled::find(key).unwrap();out.push((id,(*entry.profile().unwrap()).clone()));}
 out.into_iter().map(|(name,p)|(name,Profile::parse(p.to_bytes().as_slice()).unwrap())).collect()
}
fn main(){let args:Vec<_>=std::env::args().collect();let dir=Path::new(&args[1]);std::fs::create_dir_all(dir).unwrap();let profiles=profiles();
 for(name,p)in &profiles {std::fs::write(dir.join(format!("{name}.icc")),p.to_bytes().as_slice()).unwrap();}
 let mut stdout=std::io::BufWriter::new(std::io::stdout().lock());let mut current=None;
 for line in std::io::stdin().lock().lines(){let line=line.unwrap();let fields:Vec<_>=line.split('|').collect();
 if fields[0]=="C" {let src=&profiles.iter().find(|p|p.0==fields[1]).unwrap().1;let dst=&profiles.iter().find(|p|p.0==fields[2]).unwrap().1;let i=Intent::from_u32(fields[3].parse().unwrap()).unwrap();current=Some((Transform::new(src,dst,i,fields[4]=="1").unwrap(),src.channels(),dst.channels()));if args.iter().any(|a|a=="--warm-u16") {let(t,n,m)=current.as_ref().unwrap();let input=vec![0_u16;n*1024];let mut output=vec![0_u16;m*1024];t.convert_u16(&input,*n,&mut output,*m,false);}writeln!(stdout,"{line}").unwrap();continue;}
 let(t,n,m)=current.as_ref().unwrap();let n=*n;let m=*m;
 let output=match fields[0] {
 "F"=>{let input:Vec<f32>=fields[1].split(',').map(|v|v.parse().unwrap()).collect();let mut out=vec![-7.0;m+2];t.convert_f32(&input,n+2,&mut out,m+2,true);out.into_iter().map(|v|format!("{v:.9}")).collect::<Vec<_>>()},
 "8"=>{let input:Vec<u8>=fields[1].split(',').map(|v|v.parse().unwrap()).collect();let mut out=vec![17;m+2];t.convert_u8(&input,n+2,&mut out,m+2,true);out.into_iter().map(|v|v.to_string()).collect::<Vec<_>>()},
 "16"=>{let input:Vec<u16>=fields[1].split(',').map(|v|v.parse().unwrap()).collect();let mut out=vec![17;m+2];t.convert_u16(&input,n+2,&mut out,m+2,true);out.into_iter().map(|v|v.to_string()).collect::<Vec<_>>()},
 _=>panic!("unknown storage")};
 writeln!(stdout,"{}|{}|{}",fields[0],fields[1],output.join(",")).unwrap();
 }
}
