const el = id => document.getElementById(id);
const notice = text => el('notice').textContent = text;
const csrf = document.querySelector('meta[name=csrf-token]').content;
async function api(path, data) {
  const headers = {'X-CSRF-TOKEN':csrf, Accept:'application/json'};
  const file = data instanceof FormData;
  if (!file) headers['Content-Type'] = 'application/json';
  const r = await fetch('/dashboard/'+path,{method:data?'POST':'GET',headers,body:file?data:JSON.stringify(data)});
  if (r.status===401 && !el('auth')) location.replace('/');
  const result = await r.json().catch(()=>({}));
  if (!r.ok) throw new Error(result.message || `HTTP ${r.status}`);
  return result;
}
function run(button, task) {
  if (button.disabled) return;
  button.disabled = true;
  Promise.resolve().then(task).catch(e=>notice(e.message)).finally(()=>button.disabled=false);
}
function form(node, task) {
  node.onsubmit = e => {
    e.preventDefault();
    const data = new FormData(node);
    run(e.submitter,()=>task(Object.fromEntries(data),e.submitter.value,data));
  };
}
function button(text, task) {
  const b = document.createElement('button');
  b.textContent = text;
  b.onclick = ()=>run(b,task);
  return b;
}
let house, claim, firmware;
async function estates(selected) {
  const me = await api('me');
  const select = el('estates');
  select.replaceChildren();
  for(const m of me.memberships) if(!Array.from(select.options).some(o=>o.value===m.estate_id)) select.add(new Option('Estate '+m.estate_id,m.estate_id));
  if(selected) select.value=selected;
  await houses();
}
async function houses() {
  el('home').hidden = true;
  const id = el('estates').value;
  el('homes').hidden = !id;
  if(!id) return;
  const list = await api(`estates/${id}/houses`);
  el('houses').replaceChildren(...list.map(h=>button(h.label,async()=>{
    house=h.id;
    el('gw').value=el('claim').textContent='';
    el('activate').hidden=true;
    el('home').hidden=false;
    await devices();
  })));
}
async function devices() {
  const list=await api(`houses/${house}/devices`);
  el('devices').replaceChildren(...list.map(card));
}
function card(d) {
  const node=document.createElement('article');
  node.dataset.testid='device-card';
  const title=document.createElement('h2'); title.textContent=d.name;
  const status=document.createElement('output');
  const state=d.state || {};
  const controls=document.createElement('form');
  const field=(label,name,values)=>{
    const wrap=document.createElement('label'); wrap.textContent=label+' ';
    const input=document.createElement(values?'select':'input'); input.name=name;
    if(values) for(const v of values) input.add(new Option(v,v));
    else {input.type='number';input.min=name==='temp_c'?16:0;input.max=name==='temp_c'?30:50;}
    input.value=state[name] ?? values?.[0] ?? (name==='temp_c'?24:10);
    wrap.append(input);controls.append(wrap);
  };
  async function send(payload) {
    status.textContent='Mengirim';
    const cmd=await api(`devices/${d.id}/commands`,{source:'web',payload});
    status.textContent=cmd.status || 'pending';
    for(let i=0;i<20 && status.textContent==='pending';i++) {
      await new Promise(r=>setTimeout(r,750));
      status.textContent=(await api(`commands/${cmd.request_id}`)).status;
    }
  }
  if(d.type==='gate') {
    for(const [label,action] of [['Buka','OPEN'],['Tutup','CLOSE']]) node.append(button(label,()=>confirm(label+' gerbang?') && send({action})));
  } else {
    field('Daya','power',['true','false']);
    if(d.type==='ac') {field('Suhu','temp_c');field('Mode','mode',['COOL','HEAT','DRY','FAN']);field('Kipas','fan_speed',['AUTO','LOW','MED','HIGH']);}
    if(d.type==='tv') {field('Volume','volume');field('Input','input',['HDMI1','HDMI2','TV']);}
    const submit=document.createElement('button');submit.textContent='Kirim'; controls.append(submit);
    form(controls,data=>{
      data.power=data.power==='true';
      for(const k of ['temp_c','volume']) if(k in data) data[k]=Number(data[k]);
      return send({action:'SET',...data});
    });
    node.append(controls);
    const schedule=document.createElement('form');
    schedule.innerHTML='<input name="cron" aria-label="Cron" value="0 18 * * *" required><input name="timezone" aria-label="Zona waktu" value="Asia/Jakarta" required><label><input type="checkbox" name="power" checked> Nyalakan</label><button>Simpan jadwal</button>';
    const list=document.createElement('output');
    const load=async()=>list.textContent=(await api(`devices/${d.id}/schedules`)).map(s=>s.cron+' '+s.timezone).join(', ');
    form(schedule,async({cron,timezone,power})=>{await api(`devices/${d.id}/schedules`,{cron,timezone,action:{action:'SET',power:!!power}});await load();});
    node.append(schedule,list);load().catch(e=>notice(e.message));
  }
  node.prepend(title);node.append(status);return node;
}
if(el('auth')) form(el('auth'),async(data,action)=>{
  if(action==='register') await api('auth/register',data);
  await api('auth/login',{email:data.email,password:data.password});location.replace('/');
});
else {
  el('logout').onclick=()=>run(el('logout'),async()=>{await api('auth/logout',{});location.replace('/');});
  el('estates').onchange=()=>houses().catch(e=>notice(e.message));
  form(el('estate'),async data=>{const e=await api('estates',data);await estates(e.id);notice('Estate dibuat');});
  form(el('house'),async data=>{await api(`estates/${el('estates').value}/houses`,data);await houses();});
  form(el('gateway'),async data=>{const gw=await api(`houses/${house}/gateways`,data);el('gw').value=gw.id;claim=gw.claim_code;el('claim').textContent=`Gateway ${gw.id} MQTT ${gw.mqtt_username} claim code ${claim}`;el('activate').hidden=false;});
  el('activate').onclick=()=>run(el('activate'),async()=>{await api('gateways/claim',{claim_code:claim});claim=null;el('claim').textContent='Gateway berhasil di-claim';el('activate').hidden=true;});
  form(el('device'),async data=>{await api(`gateways/${el('gw').value}/devices`,data);await devices();});
  form(el('firmware'),async(_,__,file)=>{firmware=await api('firmware',file);el('otaStatus').textContent=firmware.sha256;el('ota').hidden=false;});
  el('ota').onclick=()=>run(el('ota'),async()=>{const job=await api('ota/jobs',{firmware_id:firmware.id,scope:'house',house_id:house});el('otaStatus').textContent='OTA '+job.job_id;});
  estates().catch(e=>notice(e.message));
}
