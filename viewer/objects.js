function element(parent,tag,text,cls){
 const node=document.createElement(tag);
 if(cls)node.className=cls;
 if(text!==undefined)node.textContent=text;
 parent.append(node);return node;
}
function row(list,label,value){
 const line=element(list,'div');
 element(line,'dt',label);element(line,'dd',value);
}
function coords([lon,lat]){
 return Math.abs(lat).toFixed(6)+'\u00b0 '+(lat>=0?'N':'S')+'   '+Math.abs(lon).toFixed(6)+'\u00b0 '+(lon>=0?'E':'W');
}
function present(data,meta,index=0,depth=m=>m+" m"){
 const box=$('results'),all=data.features;
 box.replaceChildren();$('pick').scrollTop=0;
 if(data.warnings?.length){
  const alert=element(box,'details',undefined,'warning');
  element(alert,'summary',data.warnings.some(w=>w.includes('SSE 25'))?'SSE 25 \u00b7 Expired test permit':'Chart warnings');
  for(const warning of data.warnings)element(alert,'p',warning);
 }
 if(!all.length){
  element(box,'h2','No chart object here');
  element(box,'small',coords(data.query));
  element(box,'p','Try clicking a symbol, a chart line or a shaded area.');return;
 }
 const f=all[index],p=f.properties;
 const step=element(box,'div','Object '+(index+1)+' of '+all.length,'browse');
 if(all.length>1){
  const buttons=element(step,'span');
  for(const [title,symbol,delta] of [['Previous object','\u2039',-1],['Next object','\u203a',1]]){
   const b=element(buttons,'button',symbol);b.title=title;b.setAttribute('aria-label',title);
   b.onclick=()=>present(data,meta,(index+delta+all.length)%all.length,depth);
  }
 }
 const classLabel=meta.classes?.[p.class]||p.class;
 const name=p.OBJNAM||p.NOBJNM||(p.depth_m!=null?'Sounding \u00b7 '+depth(p.depth_m):classLabel);
 element(box,'div',(name===classLabel?'':classLabel+' \u00b7 ')+p.class,'kind');
 element(box,'h2',name);
 element(box,'small',(f.geometry?'Position  ':'Clicked  ')+coords(f.geometry?.coordinates||data.query));
 const list=element(box,'dl');
 const skip=new Set(['OBJNAM','NOBJNM','AGEN','FIDN','FIDS','GRUP','PRIM','RCID','RVER','LNAM','SCAMIN','SCAMAX','OBJL','SORDAT','SORIND','INFORM','NINFOM']);
 const raw=Object.entries(p).filter(([k])=>/^[A-Z]/.test(k));
 for(const [code,value] of raw){
  if(skip.has(code)||value==='')continue;
  let desc=String(value).split(',').map(v=>meta.labels?.[code]?.[v.trim()]||v).join(', ');
  if(['VALDCO','VALSOU','DRVAL1','DRVAL2'].includes(code))desc=depth(value);
  if(['HEIGHT','ELEVAT','VERCLR'].includes(code))desc+=' m';
  if(code==='VALNMR')desc+=' NM';
  if(code==='SIGPER')desc+=' s';
  row(list,meta.names?.[code]||code,desc);
 }
 if(p.INFORM)element(box,'p',p.INFORM);
 const provenance=element(box,'dl');
 row(provenance,'Chart',p.cell);
 if('safety_contour_m' in p)row(provenance,'Safety contour',p.safety_contour_m==null?'Unavailable':depth(p.safety_contour_m));
 row(provenance,'Edition / update',p.edition+' / '+p.update);
 row(provenance,'Scale','1:'+Number(p.scale).toLocaleString('en-US'));
 const details=element(box,'details');
 element(details,'summary','S-57 attributes ('+raw.length+')');
 const table=element(details,'dl');
 for(const [k,v] of raw)row(table,k,v);
}
