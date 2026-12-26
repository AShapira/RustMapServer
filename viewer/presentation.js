// The server supplies field names, choices, defaults, viewing groups and lookup classes.
const byId = id => document.getElementById(id);
const clone = value => JSON.parse(JSON.stringify(value));
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const unit = {metres: ['m', 1], feet: ['ft', .3048], fathoms: ['fm', 1.8288]};
export function formatDepth(m, units) {
  return Number((m / unit[units][1]).toFixed(2)) + ' ' + unit[units][0];
}
const title = s => s === 'paper' ? 'Paper chart' : s === 'safety' ? 'Safety only' :
  String(s).replaceAll('_', ' ').replace(/^./, c => c.toUpperCase());
function node(parent, tag, text, cls) {
  const n = document.createElement(tag);
  if (text !== undefined) n.textContent = text;
  if (cls) n.className = cls;
  parent.append(n);
  return n;
}
function button(parent, text, action, cls) {
  const b = node(parent, 'button', text, cls);
  b.type = 'button';
  b.onclick = action;
  return b;
}
const tips = {
  safety_contour: 'Each cell highlights the requested line or the next deeper one available.',
  safety_depth: 'Emphasizes individual soundings at or below this depth.',
  shallow_contour: 'Upper end of the shallowest band in four-shade mode.',
  deep_contour: 'Start of the deepest band in four-shade mode.',
  scamin: 'Hide small details when zoomed out to reduce clutter.',
  quality: 'Show the chart’s zones of confidence in survey data.',
  overscale: 'Mark areas enlarged beyond their compilation scale.',
  date: 'Leave blank for today in UTC. Dates filter objects in the installed edition.',
  update_review: 'Orange marks show added or changed objects. Crossed marks show removals since the preceding update.'
};
const lists = ['show_groups','hide_groups','show_classes','hide_classes'];
export function setupPresentation(spec, dictionary, layer, redraw, divisions=false) {
  const dialog = byId('presentation'), body = byId('settingsBody'), tabs = byId('settingsTabs');
  const search = byId('settingsSearch'), toggle = byId('chartSettings'), more = byId('advancedSettings');
  const standalone = !spec;
  const key = 'enc-display.' + (spec?.version ?? 'basemap') + '.' + location.pathname + '.' + layer;
  const sections = ['Depths','Objects','Text','Symbols','Accuracy','Dates','Updates'];
  if (divisions) sections.push('Basemap');
  const overlays = divisions ? {
    land_borders:'Land borders', maritime_borders:'Maritime borders',
    country_names:'Country names', cities:'Cities'
  } : {};
  const allVisible = Object.fromEntries(Object.keys(overlays).map(k=>[k,true]));
  let visible = clone(allVisible), pending;
  const defaults = standalone ? {} : spec.profiles[spec.default_profile], standard = spec?.profiles.standard ?? {};
  const fields = Object.fromEntries((spec?.fields ?? []).map(f => [f.key, f]));
  const groups = new Map((spec?.groups ?? []).map(([id, name, on]) => [id, {name,on}]));
  const classes = Object.entries(spec?.classes ?? {}).map(([id, info]) => ({
    id, ...info, name: dictionary.classes?.[id] || id
  })).sort((a,b) => a.name.localeCompare(b.name));
  let current = clone(defaults), draft, advanced = false, section = 'Depths';
  try {
    const saved = JSON.parse(localStorage.getItem(key));
    for (const k of Object.keys(overlays)) {
      if (typeof saved?.basemap?.[k]==='boolean') visible[k]=saved.basemap[k];
    }
    // Keep existing layer preferences when upgrading from before Water coloring.
    if (!standalone && saved?.defaults && saved.value && !Object.hasOwn(saved.defaults,'water_coloring')) {
      const previous = {...defaults};
      delete previous.water_coloring;
      if (same(saved.defaults,previous) && same(Object.keys(saved.value),Object.keys(previous))) {
        saved.defaults = defaults;
        saved.value = {...defaults,...saved.value};
      }
    }
    if (!standalone && saved && same(saved.defaults, defaults) && same(Object.keys(saved.value),Object.keys(defaults))
        && !invalid(saved.value) && lists.every(k => saved.value[k].every(id =>
          k.endsWith('groups') ? groups.has(id) : Object.hasOwn(spec.classes,id)))) current = saved.value;
  } catch { /* Storage may be unavailable. */ }
  const groupOn = (id, d = draft) => d.show_groups.includes(id) ||
    (!d.hide_groups.includes(id) && (d.display === 'all' || groups.get(id).on));
  const checked = c => c.locked || draft.show_classes.includes(c.id) ||
    (!draft.hide_classes.includes(c.id) && groupOn(c.group));
  const textOn = id => draft.text === 'all' || draft.text === 'important' && id === 'important' ||
    draft.text === 'custom' && draft.text_groups.includes(id);
  function setList(name,id,on) {
    const set = new Set(draft[name]);
    if (on) set.add(id); else set.delete(id);
    draft[name] = [...set].sort();
  }
  function override(kind,id,on,base) {
    setList('show_'+kind,id,on && !base);
    setList('hide_'+kind,id,!on && base);
  }
  function setGroup(id,on) {
    override('groups',id,on,draft.display === 'all' || groups.get(id).on);
    for (const k of ['show_classes','hide_classes']) draft[k] = draft[k].filter(c => spec.classes[c].group !== id);
  }
  function setText(id,on) {
    draft.text_groups = spec.text_groups.map(([k]) => k).filter(textOn);
    draft.text = 'custom';
    setList('text_groups',id,on);
    if (!draft.text_groups.length) draft.text = 'none';
  }
  function invalid(d) {
    if (['shallow_contour','deep_contour','safety_contour','safety_depth'].some(k =>
      !Number.isFinite(d[k]) || d[k] < 0 || d[k] > 40000)) return 'Enter depths from 0 to 40,000 metres or their equivalent.';
    if (d.depth_shades === 4 && (d.shallow_contour > d.safety_contour || d.safety_contour > d.deep_contour))
      return 'Choose shallow ≤ safety contour ≤ deep in Depths.';
    for (const f of spec.fields) {
      const v=d[f.key];
      if (Array.isArray(f.type) && !f.type.includes(v) ||
          f.type==='boolean' && typeof v!=='boolean' ||
          f.type==='list' && !Array.isArray(v) ||
          f.type==='date' && v!==null && (!/^\d{4}-\d{2}-\d{2}$/.test(v) || v<'0001-01-01' ||
            !Number.isFinite(Date.parse(v)) || new Date(v).toISOString().slice(0,10)!==v)) return 'Check '+f.label+'.';
    }
    if (d.text_groups.some(id=>!spec.text_groups.some(([k])=>k===id)) ||
        d.show_classes.some(id=>d.hide_classes.includes(id)) || d.show_groups.some(id=>d.hide_groups.includes(id)))
      return 'Check object and text groups.';
    if (d.end_date && (!d.date || d.end_date < d.date)) return 'Select a start date on or before the end date.';
    return '';
  }
  function validate() {
    const error = invalid(draft);
    byId('settingsError').textContent = error;
    byId('applySettings').disabled = !!error;
    const picker = byId('enc-profile');
    if (picker) {
      const id=Object.keys(spec.profiles).find(id=>same(draft,spec.profiles[id])) || 'custom';
      if (id==='custom' && !picker.querySelector('[value=custom]')) picker.add(new Option('Custom','custom'));
      picker.value=id;
      const custom=picker.querySelector('[value=custom]');
      if (custom) custom.disabled=true;
    }
  }
  function apply(value, basemap) {
    current = clone(value);
    visible = clone(basemap);
    try {localStorage.setItem(key,JSON.stringify({defaults,value:current,basemap:visible}));} catch { /* private browsing */ }
    dialog.close();
    redraw();
  }
  function open() {
    draft = clone(current);
    pending = clone(visible);
    search.value = '';
    advanced = false;
    paint();
    dialog.showModal();
  }
  function repaint() {
    const pos = body.scrollTop;
    const focused = document.activeElement.id;
    const expanded = [...body.querySelectorAll('details[open]')].map(n => n.id);
    paint();
    for (const id of expanded) if (byId(id)) byId(id).open = true;
    if (focused) byId(focused)?.focus({preventScroll:true});
    body.scrollTop = pos;
  }
  function checkbox(parent, id, name, value, change, mixed=false, disabled=false) {
    const label = node(parent,'label',undefined,'option');
    node(label,'span',name);
    const input = node(label,'input');
    input.id = 'enc-'+id;
    input.type = 'checkbox';
    input.checked = value;
    input.indeterminate = mixed;
    input.disabled = disabled;
    input.onchange = () => {change(input.checked); repaint();};
    return label;
  }
  function groupToggle(parent,id,label) {
    const on = groupOn(id), members = classes.filter(c => c.group === id && !c.locked);
    const mixed = members.some(c => checked(c) !== on);
    return checkbox(parent,'group-'+id,label,on,v=>setGroup(id,v),mixed);
  }
  function menu(parent,id,label,values,value,change) {
    const line = node(parent,'label',undefined,'option');
    node(line,'span',label);
    const select = node(line,'select');
    select.id = 'enc-'+id;
    for (const v of values) select.add(new Option(title(v),v));
    select.value = value;
    select.onchange = () => {change(select.value); repaint();};
  }
  function field(k) {
    const {label,type} = fields[k];
    if (type === 'boolean') checkbox(body,k,label,draft[k],v=>draft[k]=v);
    else if (Array.isArray(type)) menu(body,k,label,type,draft[k],v=>{
      draft[k] = typeof type[0] === 'number' ? Number(v) : v;
      if (k === 'text' && v === 'custom' && !draft.text_groups.length) draft.text_groups = ['important'];
    });
    else if (type === 'depth' || type === 'date') {
      const line = node(body,'label',undefined,'option');
      node(line,'span',label);
      const box = node(line,'div',undefined,'inputBox');
      const input = node(box,'input');
      input.id = 'enc-'+k;
      if (type === 'depth') {
        const [symbol,factor] = unit[draft.depth_units];
        input.type = 'number'; input.min = 0; input.step = 'any';
        if (draft[k] !== null) input.value = +((draft[k]/factor).toFixed(5));
        node(box,'span',symbol);
        input.disabled = draft[k]!==null && ['deep_contour','shallow_contour'].includes(k) && draft.depth_shades === 2;
        input.oninput = () => {
          draft[k] = input.value === '' ? null : Number((Number(input.value)*factor).toFixed(6));
          validate(); legend();
        };
      } else {
        input.type = 'date';
        input.max = '9999-12-31';
        input.value = draft[k] || '';
        input.oninput = () => {draft[k] = input.value || null; validate();};
      }
    }
    if (k==='water_coloring') node(body,'p',draft.water_coloring==='consistent'
      ? 'Use the requested depth for water colors in every cell.'
      : 'Use each cell’s highlighted contour. Colors may change at cell edges.','hint');
    if (k==='depth_shades') {node(body,'div').id='depthLegend';legend();}
    if (tips[k] && (advanced || k==='safety_contour')) node(body,'p',tips[k],'hint');
  }
  function legend() {
    const box = byId('depthLegend');
    if (!box) return;
    box.replaceChildren();
    const colors = spec.colors[byId('palette').value];
    const bands = draft.depth_shades === 2 ? [0,3] : [0,1,2,3];
    const bar = node(box,'div',undefined,'swatches');
    bands.forEach(i=>{node(bar,'span').style.backgroundColor = colors[i];});
    const depth = z => z===null?'—':formatDepth(z,draft.depth_units);
    const safety = draft.water_coloring==='per_cell' ? 'Cell contour' : depth(draft.safety_contour);
    const cuts = bands.length === 2 ? [safety] : [depth(draft.shallow_contour),safety,depth(draft.deep_contour)];
    node(box,'small','Shallow  ·  '+cuts.join('  /  ')+'  ·  Deep');
  }
  function preset() {
    const custom = lists.some(k=>draft[k].length);
    const row = node(body,'div',undefined,'detailButtons');
    for (const id of ['standard','all','custom']) {
      const b = button(row,title(id),()=>{
        if (id === 'custom') {
          advanced = true; section = 'Objects'; search.value = '';
        } else {
          draft.display=id;
          for (const k of lists) draft[k]=[];
        }
        paint();
      });
      b.setAttribute('aria-pressed',custom ? id==='custom' : id===draft.display);
    }
  }
  function objects(filter) {
    if (!filter) {
      preset();
      node(body,'p','Expand a group to choose individual object types. Base features and required dangers stay visible.','hint');
    }
    for (const [id,{name,on}] of groups) {
      const members=classes.filter(c=>c.group===id);
      const matches=members.filter(c=>!filter || (name+' '+c.id+' '+c.name).toLowerCase().includes(filter));
      if (filter && !matches.length && !name.toLowerCase().includes(filter)) continue;
      const item = node(body,'details',undefined,'objectGroup');
      item.id='members-'+id;
      item.open=!!filter;
      const summary=node(item,'summary');
      const label=groupToggle(summary,id,name);
      label.onclick=e=>e.stopPropagation();
      node(item,'p',on ? 'Standard display' : 'Additional information','hint');
      for(const c of matches){
        const line=checkbox(item,c.id,c.name,checked(c),v=>override('classes',c.id,v,groupOn(id)),false,c.locked);
        node(line.firstChild,'small',c.id+(c.locked?' · Base':c.mixed?' · Mixed rules':''));
      }
    }
  }
  function basemap(filter) {
    for (const [id,label] of Object.entries(overlays)) {
      if (!filter || ('basemap '+label.toLowerCase()).includes(filter)) {
        checkbox(body,'overview_'+id,label,pending[id],v=>{pending[id]=v;});
      }
    }
    if (filter) return;
    const credits=node(body,'details');
    node(credits,'summary','Border styles and map credits');
    node(credits,'p','Solid lines mark land borders. Blue dashes show shared maritime borders. Outer territorial limits appear from zoom 5. Dots indicate disputes. Names appear as space allows.','hint');
    node(credits,'p','Overture Maps Divisions · © OpenStreetMap contributors (ODbL). Additional sources include geoBoundaries, Esri Community Maps contributors and Land Information New Zealand (CC BY 4.0).','hint');
  }
  function paint() {
    dialog.classList.toggle('expanded',advanced);
    tabs.hidden = search.hidden = !advanced;
    more.textContent = advanced ? '‹ Quick settings' : 'Advanced settings ›';
    tabs.replaceChildren(); body.replaceChildren(); body.scrollTop=0;
    if (standalone) {
      basemap('');
      return;
    }
    const q=advanced?search.value.trim().toLowerCase():'';
    if (!advanced) {
      if (Object.keys(spec.profiles).length>1) {
        menu(body,'profile','Profile',Object.keys(spec.profiles),spec.default_profile,id=>{if (Object.hasOwn(spec.profiles,id)) draft=clone(spec.profiles[id]);});
      }
      node(body,'h3','Chart detail');
      preset();
      node(body,'h3','Show on chart');
      groupToggle(body,'soundings','Depth soundings');
      groupToggle(body,'depth_contours','Depth contours');
      checkbox(body,'names',divisions?'Chart place names':'Place names',textOn('names'),v=>setText('names',v));
      groupToggle(body,'aids','Buoys and beacons');
      groupToggle(body,'lights','Lights');
      node(body,'h3','Water depth');
      field('depth_units'); field('safety_contour'); field('water_coloring');
      if (divisions) {
        node(body,'h3','Basemap');
        basemap('');
      }
    } else {
      for(const name of sections) {
        const b=button(tabs,name,()=>{section=name;search.value='';paint(); byId('tab-'+name).focus();});
        b.id='tab-'+name;
        b.setAttribute('aria-pressed',name===section&&!q);
        if (!q && name!==section) continue;
        const heading=node(body,'h3',name);
        if (name==='Objects') objects(q);
        else if (name==='Basemap') basemap(q);
        else for (const f of spec.fields.filter(f=>f.section===name && f.type!=='list')) {
          if (!q || (f.key+' '+name+' '+f.label+' '+(tips[f.key]||'')).toLowerCase().includes(q)) field(f.key);
        }
        if (name==='Text') for(const [id,label] of spec.text_groups){
          if (!q || (label+' text').toLowerCase().includes(q)) checkbox(body,'text-'+id,label,textOn(id),v=>setText(id,v));
        }
        if (name==='Updates' && !q) node(body,'p','Review compares the latest correction file with the preceding state. A base file alone has no separate correction to review.','hint');
        if (heading===body.lastChild) heading.remove();
        if (!q) button(body,'Reset '+name.toLowerCase(),()=>{
          if (name==='Basemap') pending=clone(allVisible);
          for (const f of spec.fields.filter(f=>f.section===name)) draft[f.key]=clone(defaults[f.key]);
          paint();
        },'minor');
      }
      if (!body.childElementCount) node(body,'p','No matching settings.');
    }
    validate();
  }
  if (standalone) {
    toggle.hidden = !divisions;
    const label = 'Basemap settings';
    toggle.title = toggle.querySelector('span').textContent = byId('settingsTitle').textContent = label;
    toggle.setAttribute('aria-label', label);
    more.hidden = true;
    byId('restoreSettings').textContent = 'Restore all overlays';
  }
  byId('serverDefaults').hidden=same(standard,defaults);
  toggle.onclick=open;
  byId('closeSettings').onclick=byId('cancelSettings').onclick=()=>dialog.close();
  byId('applySettings').onclick=()=>apply(draft,pending);
  byId('restoreSettings').onclick=byId('standardNow').onclick=()=>apply(standard,allVisible);
  byId('serverDefaults').onclick=()=>{draft=clone(defaults);pending=clone(allVisible);paint();};
  more.onclick=()=>{advanced=!advanced;search.value='';paint();};
  search.oninput=paint;
  dialog.addEventListener('keydown',e=>e.stopPropagation());
  return {
    params() {
      const out={};
      for(const [k,on] of Object.entries(visible)){
        if(!on) out['ENC_OVERVIEW_'+k.toUpperCase()]=false;
      }
      if (standalone) return out;
      for(const k of Object.keys(defaults)){
        if(!same(current[k],defaults[k])) out['ENC_'+k.toUpperCase()]=current[k] ?? '';
      }
      // Freeze UTC day for every tile, retry and pick in one displayed view.
      out.ENC_DATE=current.date || new Date().toISOString().slice(0,10);
      return out;
    },
    units:()=>current.depth_units,
    report(reports) {
      if (standalone) return;
      const removed=[...current.hide_classes.filter(id=>groups.get(spec.classes[id].group).on),...current.hide_groups.filter(id=>groups.get(id).on).map(id=>groups.get(id).name)];
      const reset=byId('standardNow');
      reset.hidden=!removed.length;
      reset.title='Restore standard display. Hidden: '+removed.join(', ');
      const notes=[];
      if(current.date) notes.push(current.date+(current.end_date?' – '+current.end_date:''));
      if(current.update_review) notes.push('Update review · latest '+Math.max(0,...reports.map(r=>r.update||0)));
      const status=byId('reviewStatus');
      status.textContent=notes.join(' · ');
      status.hidden=!notes.length;
    }
  };
}
