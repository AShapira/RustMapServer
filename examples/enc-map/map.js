"use strict";
const $ = id => document.getElementById(id);
const canvas = $("chart");
const edge = Math.PI * 6378137;
const rad = Math.PI / 180;
const project = (lon, lat) => [lon/360 + .5, .5 - Math.asinh(Math.tan(lat*rad))/(2*Math.PI)];
const unproject = (x, y) => [(x-.5)*360, Math.atan(Math.sinh((.5-y)*2*Math.PI))/rad];
const clamp = (n, a, b) => Math.max(a, Math.min(b, n));
const size = z => 256 * 2**z;

// Optional opening views for sparse or very extensive charts. These never create layers.
const harbor = ["New York Harbor", -74.031, 40.689, 14];
const inlet = ["East Rockaway Inlet", -73.746, 40.592, 14];
const bookmarks = {
  enc: [harbor, inlet, ["Vltava",14.398508,50.008093,17], ["Meuse",5.333762,50.553188,15]],
  noaa: [inlet, harbor],
  vltava: [["Vltava River",14.398508,50.008093,17]],
  wallonia: [["Meuse River",5.333762,50.553188,15]],
  enc_s63_test: [["Hansøyflua",7.800394,63.103781,15], ["Offshore wreck",6.431895,57.916085,14]]
};
let layers = [], active, wms, wmts, tiled = false;
let cx, cy, z, display, pending, drag, wheelTimer, query;
const children = (el, tag) => [...el.children].filter(e => e.localName === tag);
const all = (el, tag) => [...el.getElementsByTagNameNS("*", tag)];
const val = (el, tag) => children(el, tag)[0]?.textContent.trim();
const href = el => el.getAttributeNS("http://www.w3.org/1999/xlink","href");
const url = (path, params) => path + "?" + new URLSearchParams(params);

async function capabilities(service, version) {
  const path = "/" + service.toLowerCase();
  const request = url(path, {SERVICE:service, VERSION:version, REQUEST:"GetCapabilities"});
  const response = await fetch(request);
  if (!response.ok) throw Error(service + " discovery failed (HTTP " + response.status + ")");
  const xml = new DOMParser().parseFromString(await response.text(), "application/xml");
  const root = xml.documentElement;
  if (root.getAttribute("version") !== version || all(xml,"parsererror").length) throw Error("Invalid " + service + " capabilities");
  const op = name => {
    const spec = service === "WMS" ? all(root,name)[0] : all(root,"Operation").find(e=>e.getAttribute("name")===name);
    const item = spec && all(spec, service==="WMS" ? "OnlineResource" : "Get")[0];
    if (!item) return null;
    const endpoint = new URL(href(item), location.href);
    // The proxy supplies the configured host and optional path prefix.
    if (!endpoint.pathname.endsWith(path)) throw Error("Unsupported " + name + " endpoint");
    return {path, endpoint, spec};
  };
  const map = op(service==="WMS" ? "GetMap" : "GetTile");
  if (!map) throw Error("No map operation advertised");
  const result = {service, version, request, map, info:op("GetFeatureInfo"), entries:[]};
  if (service === "WMS") {
    if (!children(map.spec,"Format").some(f=>f.textContent==="image/png")) throw Error("WMS has no PNG output");
    for (const el of all(root,"Layer")) {
      const id = val(el,"Name");
      if (!id) continue;
      const bbox = children(el,"BoundingBox").find(e=>e.getAttribute("CRS")==="EPSG:3857");
      if (!bbox) throw Error(id + " has no Web Mercator extent");
      const [left,bottom,right,top] = ["minx","miny","maxx","maxy"].map(k=>Number(bbox.getAttribute(k)));
      if (!(left < right && bottom < top)) throw Error("Invalid extent for " + id);
      const bounds = [.5+left/(2*edge),.5-top/(2*edge),.5+right/(2*edge),.5-bottom/(2*edge)];
      const [x0,y0,x1,y1] = bounds;
      const views = (Object.hasOwn(bookmarks,id) ? bookmarks[id] : []).filter(([,lon,lat])=>{
        const [x,y] = project(lon,lat);
        return x>=x0 && x<=x1 && y>=y0 && y<=y1;
      });
      result.entries.push({id, title:val(el,"Title") || id, styles:children(el,"Style").map(s=>val(s,"Name")),
        bounds, auto:!views.length, views:[...(views.length ? views : [["Chart detail"]]),["Layer extent"]], queryable:el.getAttribute("queryable")==="1"});
    }
  } else {
    const contents = all(root,"Contents")[0];
    const grid = children(contents,"TileMatrixSet").find(g=>val(g,"Identifier")==="WebMercatorQuad");
    if (!grid) throw Error("Unsupported tile grid");
    result.grid = val(grid,"Identifier");
    result.levels = new Map();
    for (const m of children(grid,"TileMatrix")) {
      const level = Math.log2(Number(val(m,"MatrixWidth")));
      if (Number.isInteger(level) && val(m,"TileWidth")==="256" && val(m,"TileHeight")==="256")
        result.levels.set(level,val(m,"Identifier"));
    }
    for (const el of children(contents,"Layer")) {
      if (val(el,"Format")!=="image/png" || !all(el,"TileMatrixSet").some(s=>s.textContent===result.grid)) continue;
      result.entries.push({id:val(el,"Identifier"), styles:children(el,"Style").map(s=>val(s,"Identifier"))});
    }
  }
  return result;
}

function opening(layer, index, width, height) {
  const [,lon,lat,level] = layer.views[index];
  if (level != null) return [...project(lon,lat),level];
  const [x0,y0,x1,y1] = layer.bounds;
  const fit = Math.log2(Math.min(width/(x1-x0),height/(y1-y0))/256);
  return [(x0+x1)/2,(y0+y1)/2,clamp(Math.floor(fit),0,22)];
}

function makeMap(id, style, x, y, level, w, h) {
  const resolution = 2*edge/size(level);
  const dx = w*resolution/2, dy = h*resolution/2;
  const east = (2*x-1)*edge, north = (1-2*y)*edge;
  return {SERVICE:"WMS",VERSION:wms.version,REQUEST:"GetMap",LAYERS:id,STYLES:style,
    FORMAT:"image/png",TRANSPARENT:"TRUE",CRS:"EPSG:3857",WIDTH:w,HEIGHT:h,
    BBOX:[east-dx,north-dy,east+dx,north+dy].join(",")};
}

async function image(params, signal, warnings) {
  const service = params.SERVICE==="WMS" ? wms : wmts;
  const headers = warnings ? {"X-ENC-Warnings":"viewport"} : {};
  for (let attempt=0; ; attempt++) {
    const r = await fetch(url(service.map.path,params),{signal,headers});
    if (r.status===503 && attempt<3) {
      await new Promise(resolve=>setTimeout(resolve,300 * 2**attempt));
      continue;
    }
    if (!r.ok || !r.headers.get("Content-Type")?.startsWith("image/png"))
      throw Error(params.REQUEST+" failed (HTTP "+r.status+")");
    if (warnings) {
      const list = JSON.parse(r.headers.get("X-ENC-Warnings"));
      if (!Array.isArray(list)) throw Error("Missing chart warnings");
      for (const message of list) warnings.add(message);
    }
    const bmp = await createImageBitmap(await r.blob());
    if (bmp.width!==(params.WIDTH || 256) || bmp.height!==(params.HEIGHT || 256))
      throw Error("Unexpected image dimensions");
    return bmp;
  }
}

// A cell can be invisible at its full extent because of portrayal scale limits.
// Share the small WMS probe between the sidebar preview and the initial view.
async function findPreview(layer) {
  const [x,y,level]=opening(layer,0,512,416);
  const start=layer.auto ? level : Math.max(0,level-1);
  const end=layer.auto ? Math.min(22,start+7) : start;
  const thumb=layer.thumb;
  for (let zoom=start;zoom<=end;zoom++) {
    if (!thumb.isConnected) return;
    const img=await image(makeMap(layer.id,layer.styles[0]||"",x,y,zoom,512,416));
    const ctx=thumb.getContext("2d");
    ctx.clearRect(0,0,128,104);
    ctx.drawImage(img,0,0,128,104);
    img.close();
    const pixels=new Uint32Array(ctx.getImageData(0,0,128,104).data.buffer);
    if (pixels.some(p=>p!==pixels[0])) {
      if (layer.auto) layer.views[0]=["Chart detail",...unproject(x,y),zoom];
      thumb.dataset.loaded="true";
      return;
    }
  }
  thumb.title="No detail at this location";
}
function preview(layer) {
  return layer.probe ??= findPreview(layer).catch(err=>{layer.thumb.title=err.message;});
}

async function previews() {
  if (!matchMedia("(min-width:761px)").matches) return;
  const list = [...$("layers").querySelectorAll("canvas")];
  for (const [i,thumb] of list.entries()) {
    if (!thumb.isConnected) break;
    if (!thumb.dataset.loaded) await preview(layers[i]);
  }
}

function drawList() {
  $("count").textContent=layers.length;
  $("layers").replaceChildren();
  $("mobile").replaceChildren();
  layers.forEach((l,i)=>{
    const button=document.createElement("button"), text=document.createElement("span");
    const thumb=document.createElement("canvas"), code=document.createElement("code");
    thumb.width=128; thumb.height=104; l.thumb=thumb;
    button.title=l.title;
    button.dataset.layer=l.id;
    button.onclick=()=>select(i);
    text.textContent=l.title.split(" — ")[0];
    code.textContent=l.id;
    text.append(code);
    button.append(thumb,text);
    $("layers").append(button);
    $("mobile").add(new Option(text.firstChild.textContent+" · "+l.id,i));
  });
  previews();
}

function select(index) {
  active=layers[index];
  $("mobile").selectedIndex=index;
  [...$("layers").children].forEach((btn,i)=>btn.setAttribute("aria-pressed",i===index));
  $("credit").textContent=active.title;
  $("place").replaceChildren(...active.views.map(([name],i)=>new Option(name,i)));
  $("wmts").disabled=!active.tiles;
  chooseService(tiled && !!active.tiles, false);
  home();
}

function chooseService(useTiles, redraw=true) {
  tiled=useTiles;
  const svc=tiled ? wmts : wms;
  $("wmts").setAttribute("aria-pressed",tiled);
  $("wms").setAttribute("aria-pressed",!tiled);
  $("source").href=svc.request;
  $("source").textContent=svc.map.endpoint.host+" · "+svc.service+" "+svc.version;
  const previous=$("style").value;
  const styles=(tiled ? active.tiles : active).styles;
  $("style").replaceChildren(...(styles.length?styles:[""]).map(s=>new Option(s ? s[0].toUpperCase()+s.slice(1) : "Default",s)));
  if (styles.includes(previous)) $("style").value=previous;
  if (redraw) { if (display) render(); else home(); }
}

async function discover() {
  $("refresh").disabled=true;
  $("state").className="";
  $("state").textContent="Connecting…";
  try {
    const [maps,tiles]=await Promise.allSettled([capabilities("WMS","1.3.0"),capabilities("WMTS","1.0.0")]);
    if (maps.status==="rejected") throw maps.reason;
    if (!maps.value.entries.length) throw Error("No named WMS layers found");
    wms=maps.value; wmts=tiles.value;
    layers=wms.entries;
    for (const l of layers) l.tiles=wmts?.entries.find(t=>t.id===l.id);
    $("state").textContent=wmts ? "Connected" : "WMS only";
    $("state").className="live";
    drawList();
    select(Math.max(0,layers.findIndex(l=>l.id===active?.id)));
  } catch (err) {
    $("state").className="";
    $("state").textContent="Offline";
    $("message").textContent=err.message+" · Refresh to retry";
  } finally { $("refresh").disabled=false; }
}

async function home() {
  if (!active) return;
  const layer=active, index=$("place").selectedIndex;
  if (layer.auto && index===0 && layer.views[0].length===1) {
    pending?.abort();
    display=null;
    hideInfo();
    canvas.dataset.status="loading";
    canvas.width=canvas.clientWidth;
    $("warning").hidden=true;
    $("message").textContent="Finding chart detail…";
    await preview(layer);
    if (layer!==active || index!==$("place").selectedIndex) return;
  }
  [cx,cy,z]=opening(layer,index,canvas.clientWidth,canvas.clientHeight);
  render();
}
function showCoords(x,y) {
  const [lon,lat]=unproject(cx+(x-canvas.clientWidth/2)/size(z),cy+(y-canvas.clientHeight/2)/size(z));
  $("coords").textContent=Math.abs(lat).toFixed(4)+"° "+(lat<0?"S":"N")+"  ·  "+Math.abs(lon).toFixed(4)+"° "+(lon<0?"W":"E");
}
function hideInfo() {
  query?.abort();
  $("info").hidden=true;
}
async function render() {
  if (!active) return;
  clearTimeout(wheelTimer);
  pending?.abort();
  pending=new AbortController();
  const {signal}=pending;
  hideInfo();
  display=null;
  const w=Math.min(4096,canvas.clientWidth), h=Math.min(4096,canvas.clientHeight);
  const s=size(z), style=$("style").value;
  const warnings=tiled && active.id==="enc_s63_test" ? new Set() : null;
  const left=Math.round(cx*s-w/2), top=Math.round(cy*s-h/2);
  const buffer=document.createElement("canvas");
  buffer.width=w; buffer.height=h;
  const context=buffer.getContext("2d"), jobs=[];
  canvas.dataset.status="loading";
  canvas.style.transform="";
  canvas.width=w; canvas.height=h;
  $("warning").hidden=true;
  $("message").textContent="Loading chart…";
  $("zoom").textContent="Z"+z;
  showCoords(w/2,h/2);
  try {
    if (!tiled) {
      jobs.push({x:0,y:0,params:makeMap(active.id,style,cx,cy,z,w,h)});
    } else {
      const matrix=wmts.levels.get(z);
      if (matrix===undefined) throw Error("Zoom not available in WMTS");
      for (let row=Math.max(0,Math.floor(top/256)); row<Math.min(2**z,(top+h)/256); row++)
        for (let col=Math.max(0,Math.floor(left/256)); col<Math.min(2**z,(left+w)/256); col++)
          jobs.push({x:col*256-left,y:row*256-top,params:{
            SERVICE:"WMTS",VERSION:wmts.version,REQUEST:"GetTile",LAYER:active.id,STYLE:style,
            TILEMATRIXSET:wmts.grid,TILEMATRIX:matrix,TILECOL:col,TILEROW:row,FORMAT:"image/png"
          }});
    }
    let index=0;
    async function worker() {
      while (!signal.aborted && index<jobs.length) {
        const {params,x,y}=jobs[index++];
        const img=await image(params,signal,warnings);
        context.drawImage(img,x,y);
        img.close();
      }
    }
    await Promise.all(Array.from({length:Math.min(2,jobs.length)},worker));
    if (signal.aborted) return;
    canvas.getContext("2d").drawImage(buffer,0,0);
    $("warning").textContent=warnings ? [...warnings].join("\n") : "";
    $("warning").hidden=!warnings?.size;
    display=jobs;
    canvas.dataset.layer=active.id;
    canvas.dataset.service=tiled?"WMTS":"WMS";
    canvas.dataset.status="ready";
    $("message").textContent="";
    // Transparent tiles and uniform backgrounds can succeed with HTTP 200.
    const pixels=context.getImageData(0,0,w,h).data;
    const rgba=new Uint32Array(pixels.buffer);
    if (rgba.every(pixel=>pixel===rgba[0])) $("message").textContent="No detail here · Reset view or zoom in";
  } catch (err) {
    if (signal.aborted) return;
    pending.abort();
    canvas.dataset.status="error";
    $("message").textContent=err.message;
  }
}

async function identify(x,y) {
  const op=(tiled ? wmts : wms).info;
  if (!active.queryable || !op || !display) return;
  const job=display.find(j=>x>=j.x && y>=j.y && x<j.x+(j.params.WIDTH||256) && y<j.y+(j.params.HEIGHT||256));
  if (!job) return;
  hideInfo();
  query=new AbortController();
  const {signal}=query;
  const args={...job.params,REQUEST:"GetFeatureInfo",I:Math.floor(x-job.x),J:Math.floor(y-job.y),FEATURE_COUNT:5,
    ...(tiled ? {INFOFORMAT:"application/json"} : {QUERY_LAYERS:active.id,INFO_FORMAT:"application/json"})};
  $("object").textContent="Inspecting…";
  $("details").replaceChildren();
  $("info").hidden=false;
  try {
    const response=await fetch(url(op.path,args),{signal});
    if (!response.ok) throw Error("Inspection failed ("+response.status+")");
    const data=await response.json();
    if (signal.aborted) return;
    const p=data.features[0]?.properties;
    if (!p) { $("object").textContent="No object at this point"; return; }
    $("object").textContent=p.OBJNAM || p.class;
    for (const [key,value] of Object.entries({Layer:p.layer,Cell:p.cell,Class:p.class,Scale:"1:"+p.scale.toLocaleString("en-US"),Edition:p.edition,Update:p.update,Depth:p.depth_m==null?null:p.depth_m+" m"})) {
      if (value==null) continue;
      const title=document.createElement("dt"), detail=document.createElement("dd");
      title.textContent=key; detail.textContent=value;
      $("details").append(title,detail);
    }
  } catch(err) { if (!signal.aborted) $("object").textContent=err.message; }
}

function zoom(step,x=canvas.width/2,y=canvas.height/2) {
  if (!active || z==null) return;
  const level=clamp(z+step,0,22);
  const delta=1/size(z)-1/size(level);
  cx=clamp(cx+(x-canvas.width/2)*delta,0,1);
  cy=clamp(cy+(y-canvas.height/2)*delta,0,1);
  z=level;
  render();
}
function move(dx,dy) {
  cx=clamp(cx-dx/size(z),0,1);
  cy=clamp(cy-dy/size(z),0,1);
  render();
}
canvas.onpointerdown=e=>{
  if (!display || !e.isPrimary || e.button!==0) return;
  canvas.setPointerCapture(e.pointerId);
  drag=[e.clientX,e.clientY];
};
canvas.onpointermove=e=>{
  if (!active || !e.isPrimary) return;
  showCoords(e.offsetX,e.offsetY);
  if (drag) canvas.style.transform="translate("+(e.clientX-drag[0])+"px,"+(e.clientY-drag[1])+"px)";
};
canvas.onpointerup=e=>{
  if (!drag || !e.isPrimary) return;
  const dx=e.clientX-drag[0], dy=e.clientY-drag[1];
  drag=null;
  canvas.style.transform="";
  if (Math.hypot(dx,dy)>4) move(dx,dy);
  else identify(e.offsetX,e.offsetY);
};
canvas.onpointercancel=()=>{drag=null;canvas.style.transform=""};
canvas.addEventListener("wheel",e=>{
  e.preventDefault();
  clearTimeout(wheelTimer);
  wheelTimer=setTimeout(()=>zoom(-Math.sign(e.deltaY),e.offsetX,e.offsetY),80);
},{passive:false});
canvas.onkeydown=e=>{
  if (!active) return;
  const actions={ArrowLeft:()=>move(130,0),ArrowRight:()=>move(-130,0),ArrowUp:()=>move(0,130),ArrowDown:()=>move(0,-130),
    "+":()=>zoom(1),"=":()=>zoom(1),"-":()=>zoom(-1),Home:home};
  if (Object.hasOwn(actions,e.key)) { e.preventDefault(); actions[e.key](); }
};
document.addEventListener("keydown",e=>{if (e.key==="Escape") hideInfo()});
$("in").onclick=()=>zoom(1);
$("out").onclick=()=>zoom(-1);
$("home").onclick=home;
$("close").onclick=hideInfo;
$("style").onchange=render;
$("place").onchange=home;
$("wms").onclick=()=>{if (active) chooseService(false)};
$("wmts").onclick=()=>chooseService(true);
$("mobile").onchange=e=>select(e.target.selectedIndex);
$("refresh").onclick=discover;
matchMedia("(min-width:761px)").addEventListener("change",previews);
let resizeTimer;
new ResizeObserver(()=>{clearTimeout(resizeTimer); resizeTimer=setTimeout(()=>{if(active && (canvas.width!==canvas.clientWidth || canvas.height!==canvas.clientHeight)) render()},125)}).observe($("map"));
discover();
