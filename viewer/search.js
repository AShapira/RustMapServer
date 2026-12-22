// Offline OGC API Features client. All requests stay under the viewer's
// deployment prefix, even when the service advertises a different public URL.
const $=id=>document.getElementById(id);
const limit=25;
function project([lon,lat]){
 const rad=Math.max(-85.05112878,Math.min(85.05112878,lat))*Math.PI/180;
 return [(lon+180)/360,(1-Math.asinh(Math.tan(rad))/Math.PI)/2];
}
function paths({type,coordinates:c}){
 switch(type){
  case 'Point':return [[c]];
  case 'LineString':return [c];
  case 'MultiPolygon':return c.flat();
  default:return c; // Polygon or MultiLineString
 }
}

export function setupSearch({layer,dictionary,view,focus,hideDetails,lat,fetchChart}){
 const toggle=$('searchToggle'),panel=$('searchPanel'),type=$('objectType'),name=$('objectName');
 const status=$('searchStatus'),list=$('matchesList'),overlay=$('matches');
 let features=[],selected=null,request,discovery;

 async function loadTypes(){
  discovery?.abort();
  const {signal}=discovery=new AbortController();
  status.textContent='Loading object types…';
  try{
   const response=await fetchChart('features/collections',{signal});
   if(!response.ok)throw Error();
   const {collections}=await response.json(),meta=await dictionary;
   if(signal.aborted)return;
   const types=collections.filter(c=>c.layer===layer).map(c=>{
    const label=meta.classes?.[c.class];
    return new Option(label?label+' ('+c.class+')':c.class,c.id);
   });
   type.replaceChildren(...types.sort((a,b)=>a.text.localeCompare(b.text)));
   type.disabled=$('findObjects').disabled=!types.length;
   status.textContent=types.length?'':'No object types in this chart layer.';
  }catch{
   if(!signal.aborted)status.textContent='Could not load object types. Reopen search to retry.';
  }
 }

 function paint(){
  const v=view();
  if(!v||!features.length){overlay.hidden=true;return}
  const {x,y,w,h,s}=v,left=Math.round(x*s-w/2),top=Math.round(y*s-h/2);
  overlay.width=w;overlay.height=h;overlay.style.transform='none';overlay.hidden=false;
  const ctx=overlay.getContext('2d');
  ctx.lineJoin='round';ctx.lineCap='round';
  function highlight(f,active){
   const geometry=f.geometry,area=geometry.type.endsWith('Polygon');
   ctx.beginPath();
   for(const path of paths(geometry)){
    for(let i=0;i<path.length;i++){
     const [a,b]=project(path[i]),px=a*s-left,py=b*s-top;
     if(geometry.type==='Point')ctx.arc(px,py,active?11:8,0,2*Math.PI);
     else if(i===0)ctx.moveTo(px,py);
     else ctx.lineTo(px,py);
    }
    if(area)ctx.closePath();
   }
   if(area||geometry.type==='Point'){
    ctx.fillStyle=active?'#ffbe4040':'#28dbff24';ctx.fill('evenodd');
   }
   ctx.strokeStyle='#142536';ctx.lineWidth=active?7:5;ctx.stroke();
   ctx.strokeStyle=active?'#ffbe40':'#28dbff';ctx.lineWidth=active?4:2.5;ctx.stroke();
  }
  for(const f of features)if(f!==selected)highlight(f,false);
  if(selected)highlight(selected,true);
 }

 function choose(f,button){
  const v=view();
  if(!v)return;
  selected=f;
  list.querySelector('[aria-pressed=true]')?.setAttribute('aria-pressed','false');
  button.setAttribute('aria-pressed','true');
  const small=matchMedia('(max-width:700px)').matches;
  const padX=small?0:panel.offsetWidth+24,padY=small?panel.offsetHeight+12:0;
  let west=Infinity,east=-Infinity,north=Infinity,south=-Infinity;
  for(const path of paths(f.geometry))for(const point of path){
   let [a,b]=project(point);
   a+=Math.round(v.x-a);
   west=Math.min(west,a);east=Math.max(east,a);
   north=Math.min(north,b);south=Math.max(south,b);
  }
  const fit=Math.min(Math.max(1,v.w-padX-96)/(east-west),Math.max(1,v.h-padY-64)/(south-north));
  const z=Math.max(3,Math.ceil(Math.log2(Math.max(v.w,v.h)/256)),
    Math.min(22,Math.max(15,Math.log2(v.s/256)),Math.floor(Math.log2(fit/256))));
  const s=256*2**z;
  focus((west+east)/2-padX/(2*s),(north+south)/2+padY/(2*s),z);
 }

 function result(f){
  const {OBJNAM,NOBJNM,cell}=f.properties;
  const label=type.selectedOptions[0].text;
  const li=document.createElement('li'),button=document.createElement('button'),detail=document.createElement('small');
  button.type='button';button.setAttribute('aria-pressed','false');
  button.textContent=OBJNAM||NOBJNM||'Unnamed '+label;
  detail.textContent=[OBJNAM&&NOBJNM!==OBJNAM?NOBJNM:'',label,cell].filter(Boolean).join(' · ');
  button.append(detail);li.append(button);list.append(li);
  button.onclick=()=>choose(f,button);
 }

 function cancel(){
  if(!request)return;
  request.abort();request=null;status.textContent='';
 }
 function clear(){
  cancel();features=[];selected=null;overlay.hidden=true;
  list.replaceChildren();status.textContent='';
 }
 function close(){
  if(panel.hidden)return;
  discovery?.abort();clear();panel.hidden=true;
  toggle.setAttribute('aria-expanded','false');
 }
 async function search(e){
  e.preventDefault();clear();
  const v=view();
  if(!v){status.textContent='Wait for the map to finish loading.';return}
  if(v.s<256*2**10){status.textContent='Zoom in to level 10 or closer to search.';return}
  const {x,y,w,h,s}=v,left=Math.round(x*s-w/2),top=Math.round(y*s-h/2);
  const lon=p=>Math.min(180,Math.max(-180,p/s*360-180));
  const bbox=[lon(left),lat((top+h)/s),lon(left+w),lat(top/s)];
  const q=new URLSearchParams({bbox:bbox.join(','),limit:limit+1});
  if(name.value.trim())q.set('nameContains',name.value.trim());
  const endpoint='features/collections/'+encodeURIComponent(type.value)+'/items?';
  const {signal}=request=new AbortController();
  status.textContent='Searching…';
  try{
   const found=[];
   for(;;){
    const response=await fetchChart(endpoint+q,{signal});
    if(!response.ok)throw Error();
    const page=await response.json();
    if(signal.aborted)return;
    found.push(...page.features);
    const next=page.links.find(l=>l.rel==='next');
    if(!next||found.length>limit)break;
    q.set('cursor',new URL(next.href,location.href).searchParams.get('cursor'));
   }
   features=found.slice(0,limit);
   features.forEach(result);paint();
   status.textContent=found.length>limit?'Showing the first 25 matches.':
    found.length?found.length+(found.length===1?' match.':' matches.'):'No matches in this map area.';
  }catch{
   if(!signal.aborted)status.textContent='Search failed. Try searching this area again.';
  }finally{if(!signal.aborted)request=null;}
 }

 toggle.hidden=false;
 toggle.onclick=()=>{
  if(!panel.hidden){close();return}
  hideDetails();panel.hidden=false;toggle.setAttribute('aria-expanded','true');
  if(!type.length)loadTypes();
 };
 $('searchForm').onsubmit=search;
 $('clearSearch').onclick=()=>{name.value='';clear()};
 type.onchange=clear;name.oninput=clear;
 return {paint,cancel,clear,close};
}
