// Masters use a 64-unit grid. Small variants remove edge highlights and secondary details.
module.exports = function icon(kind,size){
 const tiny=size<=20, small=size<=32, edge=small?64/size:1.55
 const grad=(id,a,b)=>`<linearGradient id="${id}" x2="0" y2="1"><stop stop-color="${a}"/><stop offset="1" stop-color="${b}"/></linearGradient>`
 const p=(d,c,l='none',w=edge)=>`<path d="${d}" fill="${c}" stroke="${l}" stroke-width="${w}"/>`
 const blue='#103f79',gold='#985319',green='#085648'
 let s=''
 if(kind==='drawer'){
 s+=p('M3 29L10 11Q11 8 15 8H49Q53 8 54 11L61 29V50H3Z','#2477c8',blue)
 s+=p('M6 30L13 12H51L58 30V42H6Z','#113c70')
 s+=p(tiny?'M10 36V8H30L34 14H54V36Z':'M10 36V8Q10 5 13 5H27Q29 5 30 7L33 11H51Q54 11 54 14V36Z','url(#sun)',gold)
 if(!tiny)s+=p('M9 33V20Q9 17 12 17H52Q55 17 55 20V33Z','#fffdf2','#b77322',1.25)
 if(!small)s+=p('M13 21H51M13 24H51','none','#bbcfe0',1)
 s+=p(tiny?'M2 26H62V54Q62 58 58 58H6Q2 58 2 54Z':'M3 27H61V54Q61 59 56 59H8Q3 59 3 54Z','url(#sea)',blue)
 if(!small)s+=p('M5 54V29H59V54','none','#91ddff',1.5)+p('M7 56H57','none','#104caf',1.2)
 s+=tiny?p('M18 38H46V46H18Z','white'):p('M17 37Q17 35 20 35H44Q47 35 47 37V44Q47 48 43 48H21Q17 48 17 44Z','url(#steel)',blue)
 if(!small)s+=p('M21 39H43V43H21Z','#23446a')+p('M21 44H43','none','white',1)
 }else if(kind==='parcel'){
 s+=p('M4 16L32 4L60 16V47L32 60L4 47Z','url(#sun)',gold)
 s+=p('M5 17L32 29V59L5 46Z','#df7821')
 s+=p('M4 16L32 28L60 16M32 28V59','none',gold)
 s+=p('M14 12L24 8L52 20V32L42 36V24Z','#147b77')
 if(!small)s+=p('M8 20L28 29M35 30L40 28','none','#ffe3a2',1.4)
 s+=p('M12 26L21 30V39L27 42L16 49L6 33L12 36Z','white',tiny?'none':'#9c5017',1)
 }else{
 s+=p('M12 3H39L55 19V57Q55 61 51 61H12Q8 61 8 57V7Q8 3 12 3Z','url(#leaf)',green)
 s+=p('M39 4V16Q39 20 43 20H54Z','#bcffe4',green)
 if(!small)s+=p('M11 55V6H17M51 25V55','none','#93ebc4',1.3)
 s+=p('M20 4H32V35H20Z','#094843')
 for(let i=0;i<(tiny?4:7);i++){let y=5+i*(tiny?7:4);s+=p('M'+(i%2?25:20)+' '+y+'h7v'+(tiny?5:3)+'h-7Z','white')}
 s+=p('M19 30H33L37 49Q37 53 33 53H19Q15 53 15 49Z','url(#sun)','#71441a')
 s+=p('M21 43H31V48H21Z',green)
 }
 return `<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 64 64" stroke-linejoin="round"><defs>${grad('sea','#52bcff','#105acb')+grad('sun','#ffed92','#ffad26')+grad('steel','#ffffff','#b0d3ec')+grad('leaf','#4cce96','#098265')}</defs>${s}</svg>`
}
