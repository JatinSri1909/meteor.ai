import { callTool } from '../../shared/api.js';
import { appState } from '../../shared/state.js';

const template = `
<header><h2>Reference modeling</h2><button data-action="close" aria-label="Close">✕</button></header>
<div class="ref-layout">
<aside>
<h3>Source views</h3>
<div class="ref-row"><button data-action="add">Add images</button><button data-action="sheet">Split sheet</button></div>
<input type="file" hidden accept="image/png,image/jpeg" multiple>
<div id="ref-list"></div>
<fieldset id="ref-align">
<label>Direction<select id="ref-direction">${['front','right','back','left','top','bottom','custom','auto'].map(v=>'<option>'+v+'</option>').join('')}</select></label>
<div id="ref-angles">
<label>Azimuth °<input type="number" id="ref-angle" value="0"></label>
<label>Elevation °<input type="number" id="ref-elevation" value="0"></label>
</div>
<label id="ref-calibration" hidden>Calibration points<textarea id="ref-landmarks" rows="3" placeholder="[[x,y,z,u,v], …]" aria-label="Calibration landmarks"></textarea></label>
<label>Zoom<input type="number" id="ref-zoom" step=".05" min=".1" max="5"></label>
<label>Offset X<input type="number" id="ref-x" step=".01"></label>
<label>Offset Y<input type="number" id="ref-y" step=".01"></label>
<label>Background tolerance<input type="number" id="ref-threshold" min="0" max="255"></label>
<label>Crop in pixels<input id="ref-crop" placeholder="x,y,w,h"></label>
<label>Test only<input type="checkbox" id="ref-hold"></label>
<label>Mask brush<select id="ref-brush"><option value="0">Off</option><option value="-1">Erase</option><option value="1">Restore</option></select></label>
<label>Surface feature<input id="ref-feature" maxlength="64" placeholder="e.g. nose tip"></label>
<div class="ref-row"><button data-action="mark-feature">Mark point</button><button data-action="remove-feature">Remove point</button></div>
<div id="ref-feature-list"></div>
<div class="ref-row"><button data-action="reset-mask">Reset mask</button></div>
<div class="ref-row"><button data-action="update">Apply alignment</button><button data-action="remove">Remove</button></div>
</fieldset>
</aside>
<section class="ref-review">
<div id="ref-empty"><h3>Start with two angles</h3><p>Add front and side views of the same object. Use a transparent or plain background. For a three-column turnaround, choose Split sheet.</p></div>
<div id="ref-panes" hidden>
${['reference','color','error','overlay'].map(pass=>'<figure><figcaption>'+pass+'</figcaption><img alt="'+pass+'" id="ref-'+pass+'"></figure>').join('')}
</div>
<p id="ref-legend" hidden><b>Blue</b> missing surface · <strong>Coral</strong> extra surface</p>
<label id="ref-error-mode" hidden>Difference map<select id="ref-difference"><option value="error">Silhouette</option><option value="color_error">Color</option></select></label>
<div id="ref-color-score"></div>
<p role="status" id="ref-message"></p>
</section>
<aside>
<h3>Reconstruction</h3>
<fieldset id="ref-options">
<label>Start from<select id="ref-start"><option value="">Silhouettes</option><option value="active">Active mesh</option></select></label>
<label>Quality<select id="ref-quality"><option value="draft">Draft</option><option value="balanced">Balanced</option><option value="high">High</option></select></label>
<label>Face limit<input type="number" id="ref-budget" value="200000" min="1"></label>
<label>Round cross-sections<input type="checkbox" id="ref-round"></label>
<label>Project color<input type="checkbox" id="ref-texture" checked></label>
<label>Estimate unseen color<input type="checkbox" id="ref-estimate"></label>
<button class="primary" data-action="build">Build preview</button>
</fieldset>
<div class="ref-row"><button data-action="pause">Pause</button><button data-action="cancel">Cancel</button></div>
<progress id="ref-progress" value="0" max="1"></progress>
<div id="ref-report"></div>
<div class="ref-row"><button data-action="refine">Refine shape</button><button data-action="bake">Rebake</button></div>
<button data-action="restore">Restore checkpoint</button>
<label>Height<input type="number" id="ref-height" step=".1" value="2" min=".001"></label>
<button data-action="accept" class="primary">Add to scene</button>
<h3>Local session</h3>
<label>Name<input id="ref-name" value="default"></label>
<div class="ref-row"><button data-action="save">Save</button><button data-action="load">Load</button><button data-action="clear">Clear</button></div>
</aside></div>`;

async function tool(name, args) {
  const result = await callTool(name, args, {quiet:true});
  if (!result.ok) throw new Error(result.error);
  return result;
}

function readImage(file) {
  return new Promise((resolve,reject)=>{
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result.split(',')[1]);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

export function initReferences() {
  const dialog = document.createElement('dialog');
  dialog.id = 'reference-workspace';
  dialog.innerHTML = template;
  document.body.append(dialog);
  const el = id => dialog.querySelector('#ref-'+id);
  const button = action => dialog.querySelector('[data-action="'+action+'"]');
  const files = dialog.querySelector('[type=file]');
  let index = 0, state, timer, sheet, generation = 0;
  const message = text => { el('message').textContent = text; };
  const fail = err => message(err.message);
  const num = id => el(id).valueAsNumber;
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 512;
  canvas.id = 'ref-mask';
  el('reference').after(canvas);
  const ctx = canvas.getContext('2d');
  let strokes = [], drawing = false;
  let features = {}, marking = false, sourceBounds;
  function redrawFeatures() {
    ctx.clearRect(0,0,512,512);
    for (const [sx, sy, sr] of strokes) {
      ctx.fillStyle = sr > 0 ? '#58b870aa' : '#ff5738aa';
      ctx.beginPath();
      ctx.arc(sx * 512, sy * 512, Math.abs(sr) * 512, 0, Math.PI * 2);
      ctx.fill();
    }
    el('feature-list').textContent=Object.keys(features).join(', ');
    if (!sourceBounds) return;
    const [left,top,width,height]=sourceBounds;
    const scale=512*.85/Math.max(width,height);
    ctx.fillStyle='#22d3ee';
    for (const [name,[x,y]] of Object.entries(features)) {
      const u=256+(x-left-width*.5)*scale;
      const v=256+(y-top-height*.5)*scale;
      ctx.beginPath();
      ctx.arc(u,v,4,0,Math.PI*2);
      ctx.fill();
      ctx.fillText(name,u+6,v+4);
    }
  }
  function brush(e) {
    const sign = Number(el('brush').value);
    if (!sign || !drawing || strokes.length >= 4096) return;
    const bounds = canvas.getBoundingClientRect();
    const x = (e.clientX-bounds.left)/bounds.width;
    const y = (e.clientY-bounds.top)/bounds.height;
    if (x<0 || y<0 || x>1 || y>1) return;
    strokes.push([x,y,sign*0.02]);
    ctx.fillStyle = sign>0?'#58b870aa':'#ff5738aa';
    ctx.beginPath();
    ctx.arc(x*512,y*512,10,0,2*Math.PI);
    ctx.fill();
  }
  canvas.onpointerdown = e=>{
    if (state.running) return;
    if (marking && sourceBounds) {
      const rect=canvas.getBoundingClientRect();
      const [left,top,width,height]=sourceBounds;
      const scale=Math.max(width,height)/.85;
      const feature=el('feature').value.trim();
      if (!feature) {
        message('Enter a feature name before placing a point.');
        return;
      }
      features[feature]=[
        left+width*.5+((e.clientX-rect.left)/rect.width-.5)*scale,
        top+height*.5+((e.clientY-rect.top)/rect.height-.5)*scale,
      ];
      redrawFeatures();
      message('Apply alignment to save this point. Mark it with the same name in another view.');
      return;
    }
    drawing = true;
    canvas.setPointerCapture(e.pointerId);
    brush(e);
  };
  canvas.onpointermove = brush;
  canvas.onlostpointercapture = ()=>{drawing=false;};
  el('brush').onchange = ()=>{
    marking=false;
    redrawFeatures();
    canvas.hidden = el('brush').value==='0';
    message(canvas.hidden?'':'Paint on the reference, then apply alignment. This clears the current preview.');
  };
  const select = () => {
    const v = state.views[index];
    el('align').hidden = !v;
    el('empty').hidden = Boolean(v);
    el('panes').hidden = !v;
    if (!v) return;
    el('direction').value = v.view;
    el('angles').hidden = v.view !== 'custom';
    el('calibration').hidden = v.view !== 'auto';
    el('landmarks').value=JSON.stringify(v.landmarks||[]);
    el('angle').value = v.angle;
    el('elevation').value = v.elevation;
    el('zoom').value = v.zoom ?? 1;
    el('x').value = v.offset[0];
    el('y').value = v.offset[1];
    el('threshold').value = v.threshold ?? 32;
    el('crop').value = v.crop?.join(',') || '';
    el('hold').checked = v.holdout;
    strokes = v.strokes.slice();
    features=Object.assign(Object.create(null),v.features);
    sourceBounds=undefined;
    marking=false;
    redrawFeatures();
    el('brush').value='0';
    canvas.hidden=true;
  };
  async function preview() {
    const token = ++generation;
    el('color-score').textContent='';
    el('legend').hidden = !state.faces;
    el('error-mode').hidden = !state.faces;
    for (const pass of ['reference','color','error','overlay']) {
      const img = el(pass);
      img.hidden = !state.views.length || (pass !== 'reference' && !state.faces);
      if (img.hidden) continue;
      const r = await tool('compare_reference',{index,pass:pass==='error'?el('difference').value:pass});
      if (generation !== token) return;
      img.src = 'data:image/png;base64,'+r.image_base64;
      if (pass==='reference') { sourceBounds=r.data.bounds; redrawFeatures(); }
      if (pass==='color' && r.data.color_mae!=null) {
        el('color-score').textContent='Mean color error on overlapping pixels '+(r.data.color_mae*100).toFixed(2)+'%';
      }
    }
  }
  async function refresh(reset=true) {
    clearTimeout(timer);
    const old = state;
    state = (await tool('reconstruction_status',{})).data;
    index = Math.max(0, Math.min(index,state.views.length-1));
    const running = state.running;
    if (reset) select();
    el('list').replaceChildren(...state.views.map((v,i)=>{
      const row = document.createElement('button');
      const score = state.scores?.[i];
      row.textContent = (i+1)+' · '+v.view+(v.holdout?' (test)':'')+(score?'   '+(score.iou*100).toFixed(1)+'%':'');
      row.setAttribute('aria-pressed',String(index===i));
      row.onclick = ()=>{
        index=i;
        select();
        refresh(false).then(()=>preview()).catch(fail);
      };
      return row;
    }));
    for (const a of ['clear','load','save','sheet','add']) button(a).disabled=running;
    el('align').disabled = el('options').disabled = running;
    button('build').disabled = !state.views.length;
    button('pause').textContent = state.paused?'Resume':'Pause';
    for (const a of ['pause','cancel']) button(a).disabled = !running;
    for (const a of ['accept','refine','bake']) button(a).disabled = running || !state.faces || (a==='accept' && state.phase==='accepted');
    button('restore').disabled = running || !state.checkpoint;
    el('progress').max = state.limit || 1;
    el('progress').value = running ? state.iteration : state.faces ? el('progress').max : 0;
    const score = state.scores?.[index];
    el('report').textContent = [
      state.paused?'Paused':state.phase || 'Ready for images',
      state.faces ? state.faces.toLocaleString()+' faces' : '',
      state.initial?.[index] ? 'Initial overlap '+(state.initial[index].iou*100).toFixed(2)+'%' : '',
      score ? 'Silhouette overlap '+(score.iou*100).toFixed(2)+'%' : '',
      score ? 'Contour error '+score.contour_px.toFixed(2)+' px' : '',
      state.feature_rmse!=null ? 'Surface point depth RMS '+(state.feature_rmse*100).toFixed(2)+'% of height' : '',
      state.uncovered_faces!=null ? state.uncovered_faces+' faces without direct color' : ''
    ].filter(Boolean).join('\n');
    if (state.error) message(state.error);
    if (running && dialog.open) timer=setTimeout(()=>refresh(false).catch(fail),650);
    if (reset || old?.running && !running || !old?.faces && state.faces) await preview();
  }
  async function upload() {
    const directions = ['front','right','back','left','top','bottom'];
    for (const file of files.files) {
      const base64 = await readImage(file);
      let crops = [null];
      if (sheet) {
        const img = await createImageBitmap(file);
        const w = Math.floor(img.width/3);
        crops = [0,1,2].map(i=>[i*w,0,w,img.height]);
        img.close();
      }
      for (const [i,crop] of crops.entries()) {
        const view = sheet ? ['front','left','back'][i] : directions.find(d=>file.name.toLowerCase().includes(d)) || directions[state.views.length] || 'custom';
        state = (await tool('reference_ops',{operation:'add',base64,crop,view})).data;
        index = state.views.length-1;
      }
    }
  }
  files.onchange = async ()=>{
    message('Reading images…');
    try {await upload(); message('');} catch(e){ fail(e); }
    files.value='';
    refresh().catch(fail);
  };
  el('direction').onchange = ()=>{
    el('angles').hidden=el('direction').value!=='custom';
    el('calibration').hidden=el('direction').value!=='auto';
  };
  el('difference').onchange=()=>preview().catch(fail);
  async function act(action) {
    message('');
    if (action==='close') return dialog.close();
    if (action==='mark-feature') {
      if (!el('feature').value.trim()) throw new Error('Enter a feature name first.');
      if (!sourceBounds) throw new Error('Wait for the selected reference to load.');
      marking=true;
      el('brush').value='0';
      canvas.hidden=false;
      redrawFeatures();
      message('Click the point on the reference.');
      return;
    }
    if (action==='remove-feature') {
      delete features[el('feature').value.trim()];
      redrawFeatures();
      message('Apply alignment to save the change.');
      return;
    }
    if (action==='reset-mask') {
      strokes=[];
      return act('update');
    }
    if (action==='add'||action==='sheet') {
      sheet=action==='sheet'; files.multiple=!sheet; files.click(); return;
    }
    if (['update','remove','save','load','clear'].includes(action)) {
      const args={operation:action,index,name:el('name').value};
      if(action==='update') Object.assign(args,{
        strokes,features,landmarks:JSON.parse(el('landmarks').value),view:el('direction').value,angle:num('angle'),elevation:num('elevation'),threshold:num('threshold'),
        offset:[num('x'),num('y')],zoom:num('zoom'),holdout:el('hold').checked,
        crop:el('crop').value.trim()?el('crop').value.split(',').map(Number):null,
      });
      const result=await tool('reference_ops',args);
      if (action==='save') message('Session saved locally.');
      if (action==='load') el('quality').value=result.data.quality||'draft';
    } else if (['build','refine','bake'].includes(action)){
      const args={background:true,quality:el('quality').value,texture:el('texture').checked,estimate:el('estimate').checked};
      if (action==='build') {
        args.budget=num('budget');
        args.rounded=el('round').checked;
        if (el('start').value) {
          args.object=appState.latestState?.active_object;
          if (!args.object) throw new Error('Select a mesh in the scene first.');
        }
      }
      await tool({build:'reconstruct_model',refine:'refine_model',bake:'refine_texture'}[action],args);
    } else {
      const operation=action==='pause' && state.paused?'resume':action;
      await tool('reconstruction_control',{operation,height:num('height')});
      if (action==='accept') return dialog.close();
    }
    await refresh();
  }
  dialog.onclick = e=>{
    const action=e.target.closest('[data-action]')?.dataset.action;
    if(action) act(action).catch(fail);
  };
  dialog.onclose=()=>{clearTimeout(timer);generation++;};
  dialog.onkeydown=e=>e.stopPropagation();
  document.getElementById('reference-open').onclick=()=>{
    dialog.showModal();
    refresh().catch(fail);
  };
}
