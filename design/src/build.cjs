const fs=require('fs'),path=require('path'),cp=require('child_process'),os=require('os')
process.chdir(path.join(__dirname,'..'))
const strings=require('./strings.cjs'),icon=require('./icons.cjs'),name=strings.name
// The chosen icon: drawer, parcel or zipper.
const mark='zipper'
if(process.argv[2]==='--worker'){
 render(require(path.join(process.argv[3],'node_modules/@resvg/resvg-js')).Resvg)
 return
}
const tmp=fs.mkdtempSync(path.resolve('render-'))
try{
 cp.execSync('npm install --prefix . --cache cache --no-audit --no-fund --ignore-scripts @resvg/resvg-js@2.6.2',{cwd:tmp,stdio:'inherit'})
 cp.execFileSync(process.execPath,[__filename,'--worker',tmp],{stdio:'inherit'})
}finally{fs.rmSync(tmp,{recursive:true,force:true})}
function render(Resvg){
const navy='#112f55',blue='#105cb5',ink='#294968',paper='#f0f6fc',line='#c2d7ea',white='#ffffff',green='#087855'
const save=(f,data)=>{fs.mkdirSync(path.dirname(f),{recursive:true});fs.writeFileSync(f,data)}
const rect=(x,y,w,h,c,r=0)=>`<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="${r}" fill="${c}"/>`
const stroke=(d,c=blue,w=6)=>`<path d="${d}" stroke="${c}" stroke-width="${w}" fill="none" stroke-linecap="round" stroke-linejoin="round"/>`
const txt=(x,y,s,z=41,b=400,c=navy,a='start')=>`<text xml:space="preserve" x="${x}" y="${y}" font-family="Segoe UI" font-weight="${b}" font-size="${z}" fill="${c}" text-anchor="${a}">${s.replaceAll('&','&amp;')}</text>`
const mid=(x,y,s,z,b,c)=>txt(x,y,s,z,b,c,'middle')
const pic=(buf,x,y,w,h=w)=>`<image x="${x}" y="${y}" width="${w}" height="${h}" xlink:href="data:image/png;base64,${buf.toString('base64')}"/>`
const png=s=>new Resvg(s,{font:{loadSystemFonts:false,fontFiles:['segoeui','segoeuib','seguisb'].map(n=>path.join(process.env.WINDIR,'Fonts',n+'.ttf'))}}).render().asPng()
const draw=(w,h,s)=>png(`<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="${w}" height="${h}">${s}</svg>`)
const art=(n,x,y,w)=>pic(png(fs.readFileSync('../crates/sunduk-native/art/'+n+'.svg','utf8').replace(/width="\d+" height="\d+"/,`width="${w}" height="${w}"`)),x,y,w)
// Real screenshots.
let shots
const shot=(n,...args)=>pic(fs.readFileSync(shots+n+'.png'),...args)
const sizes=[16,20,24,32,48,64,128,256,512],marks={}
let sheet=rect(0,0,1320,560,'#fafbfc')+rect(0,560,1320,476,'#202834')
for(const [i,k] of ['drawer','parcel','zipper'].entries()){
 let x=220+i*440
 marks[k]={}
 for(const n of sizes){
 let svg=icon(k,n),buf=marks[k][n]=png(svg)
 if([16,20,24,32,512].includes(n))save('icon/'+k+(n===512?'':'-'+n)+'.svg',svg)
 if(k===mark)save('icon/icon-'+n+'.png',buf)
 }
 sheet+=mid(x,62,['A   File drawer','B   Parcel','C   Zipped file'][i],35,700)
 for(let row=0;row<2;row++){
 let y=104+row*472
 sheet+=pic(marks[k][256],x-128,y,256)
 ;[48,32,24,20,16].forEach((n,j)=>{let cx=x-144+j*72;sheet+=pic(marks[k][n],cx-n/2,y+338-n/2,n)+mid(cx,y+402,String(n),22,600,row?white:ink)})
 }
}
save('concepts.png',draw(1320,1036,sheet))
const frames=sizes.slice(0,-1),head=Buffer.alloc(6+16*frames.length)
head.writeUInt16LE(1,2);head.writeUInt16LE(frames.length,4)
let pos=head.length
frames.forEach((n,i)=>{let o=6+i*16;head[o]=head[o+1]=n%256;head.writeUInt16LE(1,o+4);head.writeUInt16LE(32,o+6);head.writeUInt32LE(marks[mark][n].length,o+8);head.writeUInt32LE(pos,o+12);pos+=marks[mark][n].length})
save('icon/icon.ico',Buffer.concat([head,...frames.map(n=>marks[mark][n])]))
const logo=(x,y,w)=>pic(marks[mark][w]||marks[mark][512],x,y,w)
let overview='',bottom=0
for(const lang of ['en','ru']){
const t=strings[lang],dir='../.github/assets/'+lang+'/'
shots=lang==='en'?'../.github/assets/':'shots/'+lang+'/'
let index=0,heights=[30,30]
function panel(f,h,s,w=1760,extra=false){
 let buf=draw(w,h,rect(0,0,w,h,paper)+s)
 save(dir+f+'.png',buf)
 if(extra)return
 if(lang==='en'){
 let col=index%2,hh=Math.round(h*840/w)
 overview+=pic(buf,30+870*col,heights[col],840,hh);heights[col]+=hh+30;bottom=Math.max(...heights)
 }
 index++
}
const title=(s)=>rect(64,62,18,59,'#ffb32b',5)+txt(111,115,s,69,700)
const brand=(n,x,y,max)=>txt(x,y,n,Math.min(158,Math.floor(max/(n.length*1.03))),700)
{
 const n=name
 panel('01-banner',512,logo(60,48,336)+brand(n,452,190,1220)+txt(460,276,t.desc,55,600)+txt(462,352,t.meta,41,600,blue)+rect(0,406,1760,106,navy)+mid(880,473,t.privacy,39,600,white))
}
panel('02-window',1320,title(t.main)+art('add',65,164,58)+txt(144,209,t.edit,39,600)+art('view',750,164,58)+txt(828,209,t.preview,39,600)+rect(56,260,1648,1036,line,4)+shot('hero',60,264,1640,1028.47))
let s=title(t.menu)+rect(674,171,1018,923,line,16)+rect(676,173,1014,919,white,14)
s+=txt(67,238,t.click,38,600,ink)+art('box',62,272,82)+txt(162,334,'Photos.zip',55,700)+rect(62,398,576,98,'#d4eaff',10)+logo(80,415,64)+txt(165,461,name,Math.min(44,Math.floor(402/name.length)),600)+stroke('M587 433l14 14-14 14',navy,5)
for(let [j,a] of [t.win,t.rar].entries())a.forEach((v,i)=>s+=txt(66,615+268*j+i*57,v,i?38:42,i?400:700,i?ink:blue))
let y=236
t.commands.forEach((v,i)=>{
 if(!v){s+=rect(695,y-24,972,2,line);y+=30;return}
 if(i===3)s+=rect(687,y-55,992,77,'#dbedff',6)
 s+=art(['open','extract','extract','extract','test','','add','box','box','box','mail','mail'][i],711,y-40,53)+txt(791,y,v.replace('@',name),40)
 y+=79
})
panel('03-explorer',1152,s)
s=title(t.drag)
t.drops.forEach(([a,b],i)=>{
 let x=62+i%2*836,y=176+Math.floor(i/2)*372
 s+=rect(x,y,798,340,white,18)
 s+='<g transform="translate(196 -40)">'+art(['s-file','s-file','s-folder','box'][i],x+45,y+78,108)+stroke('M'+(x+162)+' '+(y+134)+'h72m-20 -20l20 20-20 20',blue,7)
 s+=i===2?logo(x+249,y+75,118):art(['s-folder','box','','s-folder'][i],x+245,y+76,116)
 s+='</g>'+mid(x+399,y+221,a,49,700)+mid(x+399,y+287,b,42,400,ink)
})
panel('04-drag',948,s)
const check=(x,y)=>stroke('M'+(x-18)+' '+y+'l13 13 24-28',green,9)
s=title(t.formats)+rect(60,175,1640,100,navy,12)
let xs=[108,600,945,1263,1550]
t.cols.forEach((v,j)=>s+=txt(xs[j],240,v,41,600,white,j?'middle':'start'))
;['ZIP','7Z','RAR','TAR','TAR.GZ','TAR.ZST','GZ','ZST'].forEach((f,i)=>{
 let y=275+i*88
 s+=rect(60,y,1640,88,i%2?'#e7f0fa':white)+txt(108,y+60,f,43,700)
 for(let j=1;j<=4;j++)s+=j===4&&i>2?mid(xs[j],y+55,'—',36,400,'#677f95'):j===3&&i===2?mid(xs[j],y+58,t.via,40,700,blue):check(xs[j],y+44)
})
t.notes.forEach((v,i)=>s+=txt(82,1055+i*58,v,39,400,ink))
panel('05-formats',1224,s)
s=title(t.create)+rect(60,181,778,526,white,20)+rect(872,181,828,526,'#fff3d4',20)
s+=art('s-key',105,226,76)+txt(205,282,t.password,45,700)+txt(111,367,'ZIP, 7Z, RAR   /   AES-256',42,600,blue)+rect(110,414,670,2,line)+txt(111,502,t.cores,45,700)+txt(111,574,'ZIP, 7Z, GZ, ZST',43,600,blue)+txt(111,645,t.both,37,400,ink)
s+=txt(925,271,t.only,49,700)+txt(926,331,t.requires,38,600,'#89460a')
t.opts.forEach((v,i)=>s+=check(951,399+i*62)+txt(998,413+i*62,v,39,600))
panel('06-create',770,s)
panel('07-progress',930,title(t.progress)+txt(68,204,t.actions,44,400,ink)+shot('extract-box',60,268,795,506)+shot('extract-done',905,268,795,506)+art('test',64,818,62)+txt(146,866,t.safe,41,600))
s=title(t.parts)
t.roles.forEach((v,i)=>{
 let x=316+i*564
 s+=rect(x-255,186,510,222,white,16)+mid(x,363,v,43,600)+stroke('M'+x+' 410V478',blue,5)
 if(i===1)s+=rect(x-56,214,112,85,navy,9)+stroke('M'+(x-31)+' 238l19 17-19 17m37 0h24',white,6)
 else s+=art(i?'open':'s-desktop',x-52,205,104)
})
s+=rect(61,477,1638,139,navy,16)+mid(880,566,t.engine,58,700,white)+mid(880,709,t.tech,44,600,blue)
panel('08-architecture',774,s)
const speed=t.speed,decimal=v=>lang==='ru'?v.replace('.',','):v
s=title(speed.title)+rect(60,175,1640,94,navy,12)
speed.cols.forEach((v,i)=>s+=txt([94,362,706,1510][i],236,v,39,600,white,i===3?'middle':'start'))
const runs=[
 [0,'ZIP','0.87','4.49','7.31','5.1','8.4'],
 [0,'7Z','24.6','151.9',null,'6.2',null],
 [1,'ZIP','6.8','7.7','7.4','=','='],
 [1,'7Z','8.2','15.7','14.6','1.9','1.8'],
 [1,'RAR','7.4','12.1','7.6','1.6','='],
 [2,'ZIP','0.50','0.74','2.33','1.5','4.7'],
 [2,'7Z','2.4','6.4','4.0','2.7','1.7'],
 [2,'RAR','1.1','3.0','1.6','2.8','1.5']
]
runs.forEach(([group,format,a,b,c,r,w],i)=>{
 let top=269+i*178,max=Math.max(a,b,c)
 s+=rect(60,top,1640,178,i%2?'#e7f0fa':white)
 if(i&&runs[i-1][0]!==group)s+=rect(60,top,1640,4,line)
 s+=txt(94,top+78,speed.groups[group],39,600,blue)+txt(94,top+130,format,43,700)
 ;[a,b,c].forEach((v,j)=>{
 let y=top+52+j*51,gain=[null,r,w][j],color=j?ink:green
 s+=txt(362,y,['Sunduk 0.4.1','RustyRAR 0.3.9','WinRAR 7.11'][j],37,j?400:700,color)
 if(!v){s+=txt(706,y,speed.unavailable,37,400,ink);return}
 let width=450*v/max
 s+=rect(706,y-26,width,26,[green,'#587491','#92acc6'][j],5)+txt(724+width,y,decimal(v)+speed.unit,37,j?400:700,color)
 if(gain)s+=gain==='='?mid(1510,y,speed.same,37,400,ink):mid(1510,y,decimal(gain)+'×',39,700,navy)
 })
})
speed.notes.forEach((v,i)=>s+=txt(82,1760+i*52,v,37,400,ink))
panel('09-speed',1970,s)
panel('social',640,logo(54,85,405)+brand(name,506,296,723)+txt(514,385,t.desc,37,600)+rect(0,509,1280,131,navy)+mid(640,589,t.meta,38,600,white),1280)
}
save('overview.png',draw(1770,bottom,rect(0,0,1770,bottom,'#b8cbdf')+overview))
}
