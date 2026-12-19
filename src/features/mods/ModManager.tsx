import { useEffect, useRef, useState, type ReactNode } from "react";
import { Channel, invoke } from "@tauri-apps/api/core";
import { Cover, HomeIcon, GameBanner, type Game } from "../library/Library";
import "./mods.css";

type Release = {version: string; approved: boolean; stability: string; game_version: string; targets: { targetName: string; size: number }[]};
type Listing = {compatibility?: {EA?: {state:string;note?:string}}; mod_reference: string; name: string; downloads: number; short_description: string; logo: string; tags: {name: string}[]; authors: {user: {username: string}}[]; versions: Release[]};
type Selection = {missing?:boolean;manual?:string;description?:string;reference: string; name: string; author: string; version: string; enabled: boolean; logo: string};
type Profile = {history?:string[];id: string; name: string; group: string; picture: string; mods: Selection[]; revision: string; lastPlayed?: number};
type SharedProfile = {
  format: 1; game: "Satisfactory"; name: string; category: string; picture: string;
  mods: Omit<Selection,"description"|"logo"|"missing">[];
};
type Group = {id: string; name: string};
type Library = {groups: Group[]; profiles: Profile[]};
type Installation = {enabled:boolean;disabled:boolean;misplaced:string[];packages:Record<string,string>;path: string; build: number; active: string | null; original: boolean};
type Dialog = {title: string; body: ReactNode; action: () => void; button: string};
const id = () => crypto.randomUUID().replaceAll("-", "");
const initial: Library = {groups: [{id: "other", name: "Uncategorised"}], profiles: []};
const author = (item: Listing) => item.authors.map(a => a.user?.username).filter(Boolean).join(", ") || "Unknown author";
const query = (search: string, offset: number, references: string[] = [], tag: string | null = null) =>
  invoke<{count: number; mods: Listing[]; tags: Group[]}>("browse_mods", { search, offset, references, tag });

function issue(item: Listing) {
  const status=item.compatibility?.EA;
  if (status?.state==="Works") return "";
  return status?.note || status?.state || "Compatibility unknown";
}

function compatible(item: Listing, build?: number) {
  if (issue(item)) return undefined;
  return item.versions.find(v => {
    if (!v.approved || v.stability !== "release" || !v.targets.some(t => t.targetName === "Windows")) return false;
    if (!build || v.game_version === "*") return true;
    const match = /^(>=|<=|>|<|=)?\s*(\d+)$/.exec(v.game_version?.trim());
    if (!match) return false;
    const n = Number(match[2]);
    switch (match[1]) {
      case ">=": return build >= n;
      case "<=": return build <= n;
      case ">": return build > n;
      case "<": return build < n;
      default: return build === n;
    }
  });
}

function Logo({ url, name }: {url: string; name: string}) {
  const [failed, setFailed] = useState(false);
  return !failed && /^https:\/\/storage\.ficsit\.app\//.test(url)
    ? <img className="mm-logo" referrerPolicy="no-referrer" loading="lazy" src={url} alt="" onError={() => setFailed(true)} />
    : <b className="mm-logo">{name.slice(0, 2)}</b>;
}

function Picture({profile, game}: {profile: Profile; game?: Game}) {
  if (profile.picture) return <img alt="" className="mm-picture" src={profile.picture} />;
  return game ? <GameBanner id={game.id} desktop /> : <div className="mm-fallback">{profile.name.slice(0, 1)}</div>;
}

function Modal({children, close}: {children: ReactNode; close: () => void}) {
  const ref = useRef<HTMLDialogElement>(null);
  useEffect(() => { ref.current?.showModal(); }, []);
  return <dialog className="mm-dialog" ref={ref} onCancel={close} onPointerDown={event => {
    if (event.target === ref.current) {
      const r = ref.current.getBoundingClientRect();
      if (event.clientX < r.left || event.clientX > r.right || event.clientY < r.top || event.clientY > r.bottom) close();
    }
  }}>{children}</dialog>;
}

export function ModManager({games, play, onResult}: {onResult: (message:string, failed:boolean)=>void; games: Game[]; play: (id: number) => void}) {
  const [marked,setMarked]=useState<string[]>([]);
  const [library, setLibrary] = useState<Library>(initial);
  const [ready, setReady] = useState(false);
  const [progress, setProgress] = useState<{label:string;percent:number}>();
  const [folded, setFolded] = useState<string[]>([]);
  const fileInput = useRef<HTMLInputElement>(null);
  const [busy, setBusy] = useState("");
  const [error, setError] = useState("");
  const [source, setSource] = useState("");
  const [gameInfo, setGameInfo] = useState<Installation>();
  const [selected, setSelected] = useState("");
  const [group, setGroup] = useState("");
  const [editing, setEditing] = useState<Profile>();
  const [category, setCategory] = useState<Group>();
  const [dialog, setDialog] = useState<Dialog>();
  const [menu, setMenu] = useState<{x:number; y:number; profile?:Profile; category?:Group}>();
  const [browse, setBrowse] = useState(false);
  const [search, setSearch] = useState("");
  const [issues,setIssues]=useState<Record<string,string>>({});
  const [checking,setChecking]=useState(false);
  const [tag, setTag] = useState("");
  const [offset, setOffset] = useState(0);
  const [sort, setSort] = useState("Last played");
  const [onlyCompatible, setOnlyCompatible] = useState(true);
  const [catalogue, setCatalogue] = useState<{count: number; mods: Listing[]; tags: Group[]}>();
  const [tags,setTags] = useState<Group[]>([]);
  const [checked,setChecked] = useState(false);
  const [updates, setUpdates] = useState<Record<string, string>>({});
  const [drag, setDrag] = useState("");
  const [over, setOver] = useState("");
  const [collapsed, setCollapsed] = useState<string[]>([]);
  const [width,setWidth] = useState(218);
  const [side, setSide] = useState(true);
  const [gameSearch, setGameSearch] = useState("");
  const selectedProfile = library.profiles.find(p => p.id === selected);
  const artwork = games.find(g=>g.id===526870 || (g.source==="Epic" && g.name.toLowerCase()==="satisfactory"));
  const installs = games.filter(g => g.installation && (g.id === 526870 || (g.source === "Epic" && g.name.toLowerCase() === "satisfactory")));
  const game = installs.find(item => item.source === source) ?? installs[0];
  const artGame = game ?? artwork;
  const active = gameInfo?.disabled ? undefined : gameInfo?.active;
  const viewing = selectedProfile;
  const [refresh, setRefresh] = useState(0);
  const [image,setImage]=useState<ImageBitmap>();
  const [crop,setCrop]=useState([100,50,50]);
  const preview=useRef<HTMLCanvasElement>(null);
  useEffect(()=>()=>image?.close(),[image]);
  useEffect(()=>{setImage(undefined);},[editing?.id]);
  useEffect(()=>{
    const canvas=preview.current;
    if(!image || !canvas) return;
    const [zoom,x,y]=crop;
    const scale=Math.max(canvas.width/image.width,canvas.height/image.height)*zoom/100;
    const w=image.width*scale, h=image.height*scale;
    canvas.getContext("2d")!.drawImage(image,(canvas.width-w)*x/100,(canvas.height-h)*y/100,w,h);
  },[image,crop]);

  useEffect(()=>{
    let live=true;
    setIssues({});
    setChecking(!!viewing?.mods.length);
    if(!viewing?.mods.length) return;
    const mods=viewing.mods.filter(m=>!m.manual);
    const problems: Record<string,string>={};
    async function verify(){
      for(let i=0; i<mods.length && live; i+=24){
        const batch=mods.slice(i,i+24);
        const result=await query("",0,batch.map(m=>m.reference));
        for(const mod of batch){
          const item=result.mods.find(x=>x.mod_reference===mod.reference);
          const problem=item ? issue(item) || (!compatible({...item,versions:item.versions.filter(v=>v.version===mod.version)},gameInfo?.build)?"Version unavailable or incompatible":"") : "Missing from catalogue";
          if(problem) problems[mod.reference]=problem;
        }
      }
      if(live) setIssues(problems);
    }
    void verify().catch(()=>{if(live)setIssues(Object.fromEntries(mods.map(m=>[m.reference,"Unable to verify compatibility"])));})
      .finally(()=>{if(live)setChecking(false);});
    return ()=>{live=false;};
  },[viewing?.revision,gameInfo?.build,refresh]);

  useEffect(() => {
    let live = true;
    invoke<string | null>("mod_profiles", {data: null}).then(data => {
      if (!live) return;
      if (data) setLibrary(JSON.parse(data));
      setReady(true);
    }).catch(e => setError(String(e)));
    return () => { live = false; };
  }, []);

  useEffect(() => {
    let live = true;
    setGameInfo(undefined);
    if (game) invoke<Installation>("mod_installation", {source: game.source}).then(info => {
      if (live) setGameInfo(info);
    }).catch(e => { if (live) setError(String(e)); });
    return () => { live = false; };
  }, [game?.source, game?.installation, refresh]);

  useEffect(() => {
    if (!menu) return;
    function dismiss(event: Event) {
      if (!(event.target instanceof Element && event.target.closest(".mm-menu"))) setMenu(undefined);
    }
    function escape(event: KeyboardEvent) { if (event.key === "Escape") setMenu(undefined); }
    window.addEventListener("pointerdown", dismiss);
    window.addEventListener("scroll", dismiss, true);
    window.addEventListener("keydown", escape);
    return () => {
      window.removeEventListener("pointerdown", dismiss);
      window.removeEventListener("scroll", dismiss, true);
      window.removeEventListener("keydown", escape);
    };
  }, [menu]);

  useEffect(() => {
    if (!browse) return;
    let live = true;
    setCatalogue(undefined);
    setError("");
    const timer = window.setTimeout(() => {
      query(search, offset, [], tag || null).then(data => { if (live) { setCatalogue(data); setTags([...data.tags].sort((a,b)=>a.name.localeCompare(b.name))); } })
        .catch(e => { if (live) setError(String(e)); });
    }, 350);
    return () => { live = false; clearTimeout(timer); };
  }, [browse, search, offset, refresh, tag]);

  async function save(next: Library) {
    setBusy("Saving…");
    setError("");
    try {
      await invoke("mod_profiles", {data: JSON.stringify(next)});
      setLibrary(next);
      return true;
    } catch (e) { setError(String(e)); return false; }
    finally { setBusy(""); }
  }
  function change(profile: Profile) {
    const prior=library.profiles.find(p=>p.id===profile.id);
    if(prior && prior.revision!==profile.revision) profile={...profile,history:[...new Set([...(prior.history??[]),prior.revision])]};
    if(!prior) profile={...profile,history:[]};
    const profiles = library.profiles.some(p => p.id === profile.id)
      ? library.profiles.map(p => p.id === profile.id ? profile : p)
      : [...library.profiles, profile];
    return save({...library, profiles});
  }
  function open(profile?: Profile, catalogue = false, filter = "") {
    setMarked([]);
    setSelected(profile?.id ?? "");
    setGroup(filter);
    setBrowse(catalogue);
    setSearch("");
    setOffset(0);
    setTag("");
    setMenu(undefined);
    setChecked(false);
    setUpdates({});
    setError("");
  }
  function updateMods(profile: Profile, mods: Selection[]) {
    setMarked([]);
    setUpdates({});
    setChecked(false);
    return change({...profile, revision:id(), mods});
  }
  function confirmApply(profile: Profile, restore = false, rebuild = false) {
    if (!game || !gameInfo) return;
    const choices = profile.mods.filter(m => m.enabled).map(({reference, version, manual}) => ({reference, version, manual}));
    setDialog({
      title: rebuild ? "Rebuild "+profile.name+"?" : restore ? "Restore original mods?" : "Apply " + profile.name + "?",
      body: <><p>{restore ? "Restore the Mods folder saved before NYX took over." :
        choices.length ? "Download and install " + choices.length + " enabled mods and their required dependencies, including Satisfactory Mod Loader. Optional extras are excluded. Mods can run code on your PC." : "Switch to an empty Mods folder for vanilla play."}</p>
        <p>{gameInfo.path}\\Mods</p><p>Close Satisfactory and other mod managers first. NYX keeps the original folder and inactive profile versions beside Mods. Each version uses additional disk space.</p></>,
      button: restore ? "Restore" : rebuild ? "Rebuild" : "Apply profile",
      action: async () => {
        setBusy(restore ? "Restoring…" : "Resolving dependencies and installing…");
        setError("");
        const progress = new Channel<{label:string;percent:number}>();
        let active = true;
        progress.onmessage = value => { if (active) setProgress(value); };
        try {
          const revision = rebuild ? id() : profile.revision;
          const installed=await invoke<Installation>("apply_mods", {source: game.source, profile:revision, choices, restore, progress});
          setGameInfo(installed);
          if(rebuild && !await change({...profile,revision})) return;
          onResult(restore ? "Original Satisfactory mods restored." : "Applied Satisfactory profile " + profile.name + ".", false);
        } catch (e) {
          setError(String(e));
          onResult("Satisfactory profile failed. " + String(e), true);
        } finally { active=false; setProgress(undefined); setBusy(""); }
      }
    });
  }

  async function checkUpdates(profile: Profile) {
    setBusy("Checking versions…");
    setError("");
    const result: Record<string,string> = {};
    try {
      const remote=profile.mods.filter(m=>!m.manual);
      for (let i=0; i<remote.length; i+=24) {
        const batch = remote.slice(i,i+24);
        const response = await query("",0,batch.map(m=>m.reference));
        for (const mod of batch) {
          const item = response.mods.find(m=>m.mod_reference===mod.reference);
          const latest = item && compatible(item,gameInfo?.build);
          if (latest && latest.version.localeCompare(mod.version, undefined, {numeric:true}) > 0) result[mod.reference] = latest.version;
        }
      }
      setChecked(true);
      setUpdates(result);
      if (!Object.keys(result).length) setError("No newer compatible versions found.");
    } catch (e) { setError(String(e)); }
    finally { setBusy(""); }
  }
  function upgrade(profile: Profile, reference?: string) {
    const next = {...updates};
    const mods = profile.mods.map(m => {
      if (!next[m.reference] || (reference && m.reference !== reference)) return m;
      const version = next[m.reference];
      delete next[m.reference];
      return {...m, version};
    });
    void change({...profile,revision:id(),mods}).then(ok => { if (ok) setUpdates(next); });
  }

  async function run(label:string, action:()=>Promise<void>){
    if(busy)return;
    setBusy(label);
    setError("");
    try {await action();}
    catch(e){setError(String(e));}
    finally {setBusy("");}
  }

  function exportProfile(profile:Profile){
    const shared:SharedProfile={
      format:1,game:"Satisfactory",name:profile.name,
      category:library.groups.find(g=>g.id===profile.group)?.name??"Uncategorised",
      picture:profile.picture,
      mods:profile.mods.map(({name,author,reference,version,enabled,manual})=>({name,author,reference,version,enabled,manual}))
    };
    const local=shared.mods.filter(m=>m.manual);
    setDialog({title:"Export "+profile.name+"?",body:<>
      <p>Share the category, profile picture and {shared.mods.length} mod selections with their versions and enabled states.</p>
      <p>The file contains no mod binaries, saves, playtime or account details.</p>
      {!!local.length && <p>Send trusted copies of these local archives separately: {local.map(m=>m.name).join(", ")}.</p>}
    </>,button:"Export profile",action:()=>void run("Exporting profile…",async()=>{
      if(await invoke<boolean>("export_mod_profile",{profile:shared})){
        setDialog({title:"Profile exported",body:<p>Send the .nyxprofile file to your friend. They can open it using Import profile in Mod Manager.</p>,button:"Done",action:()=>{}});
      }
    })});
  }

  function importProfile(){
    void run("Reading profile…",async()=>{
      const result=await invoke<{profile:SharedProfile;missing:string[]}|null>("import_mod_profile");
      if(!result)return;
      const {profile,missing}=result;
      const existing=library.groups.find(g=>g.name.toLowerCase()===profile.category.toLowerCase());
      const category=existing??{id:id(),name:profile.category};
      let name=profile.name.trim();
      for(let i=2;library.profiles.some(p=>p.name.toLowerCase()===name.toLowerCase());i++){
        const suffix=" ("+i+")";
        name=profile.name.slice(0,60-suffix.length).replace(/[\uD800-\uDBFF]$/,"").trimEnd()+suffix;
      }
      const copy:Profile={id:id(),revision:id(),name,group:category.id,picture:profile.picture,
        mods:profile.mods.map(m=>({...m,logo:"",missing:missing.includes(m.reference)}))};
      setDialog({title:"Import Satisfactory profile?",button:"Import profile",body:<>
        <div className="mm-share-summary">
          {copy.picture && <img src={copy.picture} alt=""/>}
          <div><strong>{name}</strong><small>{category.name} · {copy.mods.length} mods</small></div>
        </div>
        <p>Creates a new copy. Nothing is installed until you apply the profile.</p>
        <div className="mm-share-list">{copy.mods.map(m=><div key={m.reference}>
          <div>{m.name}<small>{m.reference} · v{m.version}{m.manual?" · Local":""}</small></div>
          <span>{m.enabled?"Enabled":"Disabled"}</span>
        </div>)}</div>
        {!!missing.length && <p>Local files needed: {missing.join(", ")}. Use Import mod to supply each trusted archive, or disable those mods.</p>}
      </>,action:()=>void run("Importing profile…",async()=>{
        const groups=existing?library.groups:[...library.groups,category];
        if(await save({groups,profiles:[...library.profiles,copy]})){
          setCollapsed(ids=>ids.filter(x=>x!==category.id));
          setFolded(ids=>ids.filter(x=>x!==category.id));
          open(copy);
        }
      })});
    });
  }

  function toggleMods(){
    if(!game || !gameInfo)return;
    const enable=gameInfo.disabled;
    setDialog({title:enable?"Enable mods?":"Disable mods?",button:enable?"Enable":"Disable",
      body:<p>Close Satisfactory and other mod managers first. {enable?"Restore this installation’s previous mod folder.":"Play without mods while keeping this profile and its files."}</p>,
      action:()=>void run("Switching mods…",async()=>{
        setGameInfo(await invoke<Installation>("toggle_mods",{source:game.source,enable}));
      })});
  }

  function deleteProfile(profile:Profile){
    void run("Checking profile folders…",async()=>{
      const args={profile:profile.id,sources:[...new Set(installs.map(g=>g.source))]};
      const paths=await invoke<string[]>("profile_folders",{...args,review:null});
      setDialog({title:"Delete "+profile.name+"?",button:"Delete profile",body:<>
        <p>Remove this profile from NYX. This cannot be undone inside NYX.</p>
        {paths.length?<><p>Close Satisfactory first. These folders will go to the Recycle Bin, including any active copy listed here.</p>
          {paths.map(p=><p key={p}><code>{p}</code></p>)}</>:<p>No linked folders found in detected installations.</p>}
        <p>Original mods, imported source archives and unlinked folders are kept.</p></>,
        action:()=>void run("Removing profile…",async()=>{
          await invoke("profile_folders",{...args,review:paths});
          if(await save({...library,profiles:library.profiles.filter(p=>p.id!==profile.id)})){
            if(selected===profile.id)open();
            setRefresh(x=>x+1);
          }
        })});
    });
  }

  function importMod(profile:Profile){
    setDialog({title:"Import local mod",button:"Choose archive",body:<p>Choose a trusted Windows .smod or .zip with one .uplugin at the archive root. Local mods can run code and are not verified by ficsit.app. NYX keeps a copy in application data. Apply the profile to install it.</p>,
      action:()=>void run("Reading local mod…",async()=>{
        const mod=await invoke<Selection|null>("import_mod");
        if(!mod)return;
        const existing=profile.mods.find(m=>m.reference.toLowerCase()===mod.reference.toLowerCase());
        const add=()=>updateMods(profile,existing?profile.mods.map(m=>m===existing?{...mod,enabled:existing.enabled}:m):[...profile.mods,mod]);
        if(existing)setDialog({title:"Replace "+existing.name+"?",body:<p>{existing.manual && mod.manual!==existing.manual?"This archive differs from the profile fingerprint. ":""}Use the imported {mod.name} v{mod.version} in this profile?</p>,button:"Replace",action:()=>void add()});
        else await add();
      })});
  }

  function details(reference:string,version?:string,local?:Selection){
    type Info=Omit<Listing,"versions"> & {full_description:string;versions:Array<Release & {dependencies:Array<{mod_id:string;optional:boolean;condition:string}>}>};
    void run("Loading mod details…",async()=>{
      const item=local?.manual?null:await invoke<Info>("mod_details",{reference});
      const release=item?.versions.find(v=>v.version===version)??(!version?item?.versions[0]:undefined);
      const description=local?.manual?local.description:(item?.full_description||item?.short_description||"")
        .replace(/<li\b[^>]*>/gi,"• ").replace(/<\/?(?:p|div|li|br|h[1-6])\b[^>]*>/gi,"\n")
        .replace(/<[^>]+>/g,"").replace(/&nbsp;/gi," ").replace(/&amp;/gi,"&")
        .replace(/&quot;/gi,'"').replace(/&#39;|&apos;/gi,"'").replace(/&lt;/gi,"<").replace(/&gt;/gi,">")
        .replace(/\n\s*\n\s*\n/g,"\n\n").trim();
      setDialog({title:item?.name??local?.name??reference,button:"Done",body:<>
        <p>{item?author(item):local?.author} · v{version??release?.version??"?"} · {item?item.downloads.toLocaleString()+" downloads":"Local archive"}</p>
        {item && <small>{item.tags.map(t=>t.name).join(" · ")}</small>}
        <div className="mm-description">{description||"No description provided."}</div>
        {release && <p>Game build {release.game_version}</p>}
        {release?.dependencies.map(dep=><p key={dep.mod_id}>{dep.mod_id} {dep.condition} · {dep.optional?"Optional":"Required"}</p>)}
        </>,action:()=>{}});
    });
  }

  async function picture(file?: File) {
    if (!file || !editing) return;
    try {
      if (!["image/jpeg","image/png","image/webp"].includes(file.type) || file.size > 10 * 1024 * 1024) throw Error("Choose a PNG, JPEG or WebP up to 10 MiB.");
      const image = await createImageBitmap(file);
      if(!fileInput.current) {image.close();return;}
      setCrop([100,50,50]);
      setImage(image);
    } catch (e) { setError(String(e)); }
  }

  function reorder(target: string) {
    const groups = [...library.groups];
    const from = groups.findIndex(g=>g.id===drag);
    const to = groups.findIndex(g=>g.id===target);
    if (from>=0 && to>=0 && from!==to) {
      groups.splice(to,0,...groups.splice(from,1));
      void save({...library,groups});
    }
    setDrag("");
    setOver("");
  }
  function draggable(item: Group) {
    return {
      draggable:true,
      onDragStart:(event:React.DragEvent) => { event.dataTransfer.setData("text/plain",item.id); setDrag(item.id); },
      onDragOver:(event:React.DragEvent) => { if (drag) { event.preventDefault(); setOver(item.id); } },
      onDrop:(event:React.DragEvent) => {event.preventDefault();reorder(item.id);},
      onDragEnd:()=>{setDrag("");setOver("");},
      onContextMenu:(event:React.MouseEvent) => {event.preventDefault();setMenu({x:event.clientX,y:event.clientY,category:item});}
    };
  }
  const matches = (s:string) => s.toLowerCase().includes(search.toLowerCase());
  const visible = catalogue?.mods.filter(m => (!onlyCompatible || !!compatible(m, gameInfo?.build)));

  const targetProfile = menu?.profile;
  const targetGroup = menu?.category;
  const hasUpdates = Object.keys(updates).length;
  const rows=viewing?.mods.filter(m=>matches(m.name+" "+m.author))??[];
  const allMarked=!!rows.length && rows.every(m=>marked.includes(m.reference));
  const blocked=viewing?.mods.filter(m=>m.enabled && (m.missing || issues[m.reference])) ?? [];
  const selectedIsActive = viewing && viewing.revision === active;
  const repair=selectedIsActive && !!gameInfo?.misplaced?.length;
  const dependencies=Object.entries(gameInfo?.packages??{}).filter(([name])=>!viewing?.mods.some(m=>m.enabled&&m.reference===name));
  return <div className="library mm">
    <div className="library-toolbar">
      <h1>Mod Manager</h1>
      {viewing?<button disabled={!!busy} onClick={()=>exportProfile(viewing)}>Export profile</button>:
        <button disabled={!ready||!!busy} onClick={importProfile}>Import profile</button>}
      {gameInfo && (gameInfo.disabled || gameInfo.active) && <button disabled={!!busy} onClick={toggleMods}>{gameInfo.disabled?"Enable mods":"Disable mods"}</button>}
      {viewing && <button disabled={!!busy} onClick={()=>open()}>‹ Profiles</button>}
      {viewing ? <button disabled={!!busy} className="primary-action" onClick={()=>open(viewing,true)}>＋ Add mods</button> :
        <button className="primary-action" disabled={!ready || !!busy} onClick={()=>setEditing({id:id(),name:"",group:group||"other",picture:"",mods:[],revision:id()})}>＋ New profile</button>}
    </div>
    {busy && <div role="status" className="mm-progress">
      <span>{progress?.label ?? busy}</span>
      {progress && <strong>{progress.percent}%</strong>}
      <progress aria-label={progress?.label ?? busy} max={100} value={progress?.percent}/>
    </div>}
    {error && <p role="alert">{error}</p>}
    <div className={"library-layout"+(side?" with-list":"")} inert={!!busy} style={{"--library-list-width":width+"px"} as React.CSSProperties}>
      <div className="library-sidebar-frame">
        {side && <div className="library-divider" role="separator" aria-label="Resize supported games" onPointerDown={event=>event.currentTarget.setPointerCapture(event.pointerId)}
          onPointerMove={event=>{if(event.currentTarget.hasPointerCapture(event.pointerId)) setWidth(Math.min(400,Math.max(155,event.clientX-event.currentTarget.parentElement!.getBoundingClientRect().left)));}}/>}
        {!side && <button className="library-home collapsed-home" aria-label="Expand supported games" title="Expand supported games" onClick={()=>setSide(true)}><HomeIcon/></button>}
        {side && <div className="library-sidebar mm-sidebar">
          <div className="library-home-header">
            <button className="library-home" title="Collapse supported games" onClick={()=>setSide(false)}><HomeIcon/> Supported games</button>
            <button className="collection-create" aria-label="New category" title="New category" onClick={()=>setCategory({id:id(),name:""})}><svg width="8" height="8" viewBox="0 0 16 16" aria-hidden="true"><path d="M8 2v12M2 8h12" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round"/></svg></button>
          </div>
            <input className="library-sidebar-search" placeholder="Find game…" value={gameSearch} onChange={e=>setGameSearch(e.target.value)}/>
            {"satisfactory".includes(gameSearch.toLowerCase()) && <button className="mm-game" onClick={()=>open()}><span className="mm-thumb">{artGame?<Cover game={artGame} desktop thumbnail/>:"S"}</span>Satisfactory <small>{library.profiles.length}</small></button>}
            <b className="mm-caption">Categories</b>
            <div className="library-sidebar-scroll">
              <button className="mm-group" aria-pressed={!group&&!viewing} onClick={()=>open()}>All profiles <small>{library.profiles.length}</small></button>
              {library.groups.map(item=>{
                const profiles=library.profiles.filter(p=>p.group===item.id);
                const closed=folded.includes(item.id);
                return <div key={item.id}>
                  <div {...draggable(item)} className={"mm-section"+(over===item.id?" mm-over":"")}>
                    <button aria-label={"Toggle "+item.name} aria-expanded={!closed} onClick={()=>setFolded(closed?folded.filter(x=>x!==item.id):[...folded,item.id])}>{closed?"›":"⌄"}</button>
                    <button className="mm-group" aria-pressed={group===item.id} onClick={()=>open(undefined,false,item.id)}>{item.name}<small>{profiles.length}</small></button>
                  </div>
                  {!closed && profiles.map(p=><button key={p.id} className="mm-profile-link" aria-pressed={selected===p.id}
                    onContextMenu={e=>{e.preventDefault();setMenu({profile:p,x:e.clientX,y:e.clientY});}} onClick={()=>open(p)}>
                    <span className="mm-thumb">{p.picture?<img src={p.picture} alt=""/>:artGame?<Cover game={artGame} desktop thumbnail/>:"S"}</span>
                    <span>{p.name}</span>
                  </button>)}
                </div>;
              })}
            </div>
            <small>Game installation</small>
            {game ? <select value={game.source} onChange={e=>{setSource(e.target.value);setUpdates({});setChecked(false);}}>
              {installs.map(g=><option key={g.id} value={g.source}>{g.source} · {g.installation?.slice(0,2)}</option>)}
            </select> : <small>Install Satisfactory and rescan Games to apply profiles.</small>}
            {gameInfo && <small>Build {gameInfo.build}</small>}
            {gameInfo && <small>{gameInfo.enabled?"Mods enabled":"Mods disabled"}</small>}
            {gameInfo?.original && !gameInfo.disabled && <button onClick={()=>confirmApply(viewing??{id:"",name:"",group:"",picture:"",mods:[],revision:"restore"},true)}>Restore original mods</button>}
        </div>}
      </div>
      <div className="library-results" key={selected+String(browse)+offset}>
        {!viewing ? <>
          <div className="mm-line"><h2>Satisfactory</h2><input type="search" placeholder="Search profiles…" value={search} onChange={e=>setSearch(e.target.value)}/>
            <select value={sort} onChange={e=>setSort(e.target.value)}>{["Last played","Name A–Z","Mod count"].map(s=><option key={s}>{s}</option>)}</select></div>
          {library.groups.filter(g=>!group||g.id===group).map(item=>{
            const profiles = library.profiles.filter(p=>p.group===item.id && matches(p.name)).sort((a,b)=>sort==="Name A–Z"?a.name.localeCompare(b.name):sort==="Mod count"?b.mods.length-a.mods.length:(b.lastPlayed??0)-(a.lastPlayed??0));
            const closed = collapsed.includes(item.id);
            return <div key={item.id}>
              <div {...draggable(item)} className={"mm-heading"+(over===item.id?" mm-over":"")}>
                <button aria-expanded={!closed} onClick={()=>setCollapsed(closed?collapsed.filter(x=>x!==item.id):[...collapsed,item.id])}>{closed?"›":"⌄"}　{item.name} <small>({profiles.length})</small></button>
                <span>⠿</span>
              </div>
              {!closed && <div className="mm-grid">{profiles.map(profile=>
                <button className="mm-card" key={profile.id} onClick={()=>open(profile)} onContextMenu={e=>{e.preventDefault();setMenu({profile,x:e.clientX,y:e.clientY});}}>
                  <div className="mm-art"><Picture profile={profile} game={artGame}/>{active===profile.revision && <small>● Active</small>}</div>
                  <div className="mm-caption"><strong>{profile.name}</strong><small>{profile.mods.length} mods · {profile.lastPlayed?new Date(profile.lastPlayed).toLocaleDateString():"Never launched"}</small></div>
                </button>)}</div>}
            </div>;
          })}
          {ready && !library.profiles.length && <div className="mm-empty"><h2>Create your first profile</h2><p>Use New profile to choose a picture and category, then add mods from ficsit.app.</p></div>}
        </> : <>
          <div className="mm-summary mm-line">
            <div className="mm-art"><Picture profile={viewing} game={artGame}/></div>
            <div><h2>{viewing.name}</h2><small>Satisfactory · {viewing.mods.length} mods {selectedIsActive?"· Active":""}</small></div>
            <button onClick={()=>setEditing(viewing)} title="Edit profile">⚙</button>
            <button className="primary-action" disabled={!gameInfo||gameInfo.disabled||checking||!!blocked.length||repair} onClick={()=>{
              if (selectedIsActive && game) { play(game.id); void change({...viewing,lastPlayed:Date.now()}); }
              else confirmApply(viewing);
            }}>{selectedIsActive?"▷ Play":"Apply profile"}</button>
          </div>
          {repair && game && gameInfo && !gameInfo.disabled && <div className="mm-line">
            <span>{gameInfo.misplaced.length} mods need to move into GameFeatures before playing.</span>
            <button onClick={()=>setDialog({title:"Repair mod folders?",button:"Repair",body:<p>Close Satisfactory and Satisfactory Mod Manager. NYX will move these mods into GameFeatures without downloading them again. {gameInfo.misplaced.join(", ")}</p>,
              action:async()=>{
                setBusy("Repairing mod folders…"); setError("");
                try { setGameInfo(await invoke<Installation>("repair_mod_layout",{source:game.source,profile:viewing.revision})); }
                catch(e){setError(String(e));}
                finally{setBusy("");}
              }})}>Repair folders</button>
          </div>}
          {checking && <small role="status">Checking mod compatibility…</small>}
          {!!blocked.length && <p role="alert">{blocked[0].name} · {blocked[0].missing?"Use Import mod to supply the missing local archive":issues[blocked[0].reference]}. Disable affected mods or update them before applying or playing.</p>}
          <div className="mm-tabs"><button aria-pressed={!browse} onClick={()=>open(viewing)}>Profile mods ({viewing.mods.length})</button>
            <button aria-pressed={browse} onClick={()=>open(viewing,true)}>Browse mods</button><small>ficsit.app</small></div>
          <div className="mm-line">
            <button onClick={()=>importMod(viewing)}>Import mod</button>
            {!browse && !!marked.length && <button onClick={()=>setDialog({title:"Remove "+marked.length+" mods?",body:<p>{viewing.mods.filter(m=>marked.includes(m.reference)).map(m=>m.name).join(", ")}. Apply the profile to update Satisfactory.</p>,button:"Remove selected",action:()=>updateMods(viewing,viewing.mods.filter(m=>!marked.includes(m.reference)))})}>Remove selected ({marked.length})</button>}
            {!browse && <button disabled={!viewing.mods.some(m=>!m.manual)} onClick={()=>hasUpdates?upgrade(viewing):void checkUpdates(viewing)}>{hasUpdates?"Update all ("+hasUpdates+")":"Check for updates"}</button>}
            <input type="search" placeholder="Search mods…" value={search} onChange={e=>{setSearch(e.target.value);setOffset(0);}}/>
            {browse && <>
              <div className="mm-filter" onBlur={e=>{if(!e.currentTarget.contains(e.relatedTarget as Node | null))e.currentTarget.querySelector("details")!.open=false;}}
              onKeyDown={e=>{if(e.key==="Escape")e.currentTarget.querySelector("details")!.open=false;}}>
              <details><summary>{tags.find(t=>t.id===tag)?.name||"All categories"}　⌄</summary>
                <div>{[{id:"",name:"All categories"},...tags].map(t=><button key={t.id} aria-pressed={tag===t.id}
                  onClick={e=>{e.currentTarget.closest("details")!.open=false;setTag(t.id);setOffset(0);}}>{t.name}</button>)}</div>
              </details></div>
              <label><input type="checkbox" checked={onlyCompatible} onChange={e=>setOnlyCompatible(e.target.checked)}/>{gameInfo?"Compatible only":"Windows releases"}</label>
              <button onClick={()=>setRefresh(refresh+1)} title="Refresh">↻</button>
            </>}
          </div>
          {browse ? <>
            {catalogue ? <div className="mm-line mm-pagination"><small>{catalogue.count} results · Page {1+offset/24} of {Math.max(1,Math.ceil(catalogue.count/24))}</small>
              <button disabled={!offset} onClick={()=>{setOffset(offset-24);}}>‹ Previous</button>
              <button disabled={offset+24>=catalogue.count} onClick={()=>{setOffset(offset+24);}}>Next ›</button></div> : !error && <p>Loading catalogue…</p>}
            {!visible?.length && catalogue && <p>No matching mods on this page.</p>}
            {onlyCompatible && catalogue && visible && visible.length<catalogue.mods.length && <small>{catalogue.mods.length-visible.length} unavailable on this page. Clear the compatibility filter to see why.</small>}
          <div className="mm-grid mm-browse">{visible?.map(item=>{
              const version=compatible(item,gameInfo?.build);
              const added=viewing.mods.some(m=>m.reference===item.mod_reference);
              return <article key={item.mod_reference} onClick={e=>{if(!(e.target as Element).closest("button"))details(item.mod_reference,version?.version);}}>
                <div className="mm-line"><Logo url={item.logo} name={item.name}/><div><button className="mm-mod-title" onClick={()=>details(item.mod_reference,version?.version)}>{item.name}</button><small>by {author(item)}</small></div></div>
                <p>{item.short_description}</p>
                <small>{item.tags.map(t=>t.name).join(" · ")}　{item.downloads.toLocaleString()} downloads</small>
                <div className="mm-line"><small>{version?"v"+version.version:issue(item)||"No matching Windows release"}</small>
                  <button disabled={added||!version} onClick={()=>version && updateMods(viewing,[...viewing.mods,{reference:item.mod_reference,name:item.name,version:version.version,author:author(item),enabled:true,logo:item.logo}])}>{added?"Added ✓":"＋ Add to profile"}</button></div>
              </article>;
            })}</div>
          </> : <>
            {!viewing.mods.length && <p>Browse mods to add your first mod, or apply an empty profile to play vanilla.</p>}
            {!!viewing.mods.length && <div className="mm-table">
              <div><label><input type="checkbox" aria-label="Select visible mods" checked={allMarked} disabled={!rows.length} onChange={()=>setMarked(allMarked?marked.filter(id=>!rows.some(m=>m.reference===id)):[...new Set([...marked,...rows.map(m=>m.reference)])])}/> Name</label><b>Action</b><b>Author</b><b>Enabled</b><span/></div>
              {rows.map(m=><div key={m.reference} onClick={e=>{if(!(e.target as Element).closest("button,input,label"))details(m.reference,m.version,m);}}>
                <div className="mm-line"><input type="checkbox" aria-label={"Select "+m.name} checked={marked.includes(m.reference)} onChange={e=>setMarked(e.target.checked?[...marked,m.reference]:marked.filter(x=>x!==m.reference))}/><Logo url={m.logo} name={m.name}/><div><button className="mm-mod-title" onClick={()=>details(m.reference,m.version,m)}>{m.name}</button><small>v{m.version}</small></div></div>
                {updates[m.reference]?<button onClick={()=>upgrade(viewing,m.reference)}>Update</button>:<small>{m.missing?"File needed":m.manual?"Local":issues[m.reference] || (checked?"Up to date":"Selected")}</small>}
                <small>{m.author}</small>
                <input type="checkbox" role="switch" aria-label={"Enable "+m.name} checked={m.enabled} onChange={()=>updateMods(viewing,viewing.mods.map(x=>x===m?{...m,enabled:!x.enabled}:x))}/>
                <button title="Remove mod" onClick={()=>setDialog({title:"Remove "+m.name+"?",body:"Remove this mod from "+viewing.name+"?",button:"Remove",action:()=>updateMods(viewing,viewing.mods.filter(x=>x!==m))})}>×</button>
              </div>)}
            </div>}
            {selectedIsActive && dependencies.length>0 && <section className="mm-deps">
              <h3>Installed dependencies ({dependencies.length})</h3>
              {dependencies.filter(([name])=>matches(name)).map(([name,version])=><div key={name}>
                <button className="mm-mod-title" onClick={()=>details(name,version)}>{name==="SML"?"Satisfactory Mod Loader (SML)":name}</button><small>v{version}</small>
              </div>)}
            </section>}
            {!!viewing.mods.length && <div className="mm-line"><small>Missing files? Rebuild downloads enabled mods and required dependencies again. The previous folder is kept.</small>
              <button disabled={!gameInfo||gameInfo.disabled||checking||!!blocked.length} onClick={()=>confirmApply(viewing,false,true)}>Rebuild profile</button></div>}
            {!selectedIsActive && !gameInfo?.disabled && !!viewing.mods.length && <p>Apply profile to install enabled mods and required dependencies.</p>}
          </>}
        </>}
      </div>
    </div>
    {menu && <div className="mm-menu" style={{left:Math.min(menu.x,window.innerWidth-210),top:Math.min(menu.y,window.innerHeight-248)}} onClick={()=>setMenu(undefined)}>
      {targetProfile && <>
        <button onClick={()=>open(targetProfile)}>Open profile</button>
        <button onClick={()=>setEditing(targetProfile)}>Edit profile</button>
        <button onClick={()=>exportProfile(targetProfile)}>Export profile</button>
        <button onClick={()=>{setEditing(targetProfile);requestAnimationFrame(()=>fileInput.current?.click());}}>Customise artwork</button>
        <button onClick={()=>setEditing({...targetProfile,id:id(),revision:id(),lastPlayed:undefined,name:targetProfile.name+" copy"})}>Duplicate profile</button>
        <button onClick={()=>deleteProfile(targetProfile)}>Delete profile</button>
      </>}
      {targetGroup && <>
        <button disabled={targetGroup.id==="other"} onClick={()=>setCategory(targetGroup)}>Rename category</button>
        <button disabled={targetGroup.id==="other"} onClick={()=>setDialog({title:"Delete category?",body:"Profiles will move to Uncategorised.",button:"Delete",action:()=>{
          void save({groups:library.groups.filter(g=>g!==targetGroup),profiles:library.profiles.map(p=>p.group===targetGroup.id?{...p,group:"other"}:p)});
          setGroup("");
        }})}>Delete category</button>
      </>}
    </div>}
    {editing && <Modal close={()=>setEditing(undefined)}><form onSubmit={async e=>{
      e.preventDefault();
      if (editing.name.trim() && await change({...editing,name:editing.name.trim(),picture:preview.current?.toDataURL("image/jpeg",0.85) ?? editing.picture})) { setEditing(undefined); setGroup(""); }
    }}>
      <h2>{library.profiles.some(p=>p.id===editing.id)?"Edit":"New"} profile</h2>
      {image ? <>
        <canvas className="mm-crop" ref={preview} width="640" height="360"/>
        {["Zoom","Horizontal position","Vertical position"].map((label,index)=><label className="mm-slider" key={label}>{label}
          <input type="range" min={index?0:100} max={index?100:250} value={crop[index]}
            onChange={e=>setCrop(crop.map((v,i)=>i===index?Number(e.target.value):v))}/></label>)}
      </> : <div className="mm-art"><Picture profile={editing} game={artGame}/></div>}
      <input hidden ref={fileInput} type="file" accept="image/jpeg,image/png,image/webp" onChange={e=>{void picture(e.target.files?.[0]);e.target.value="";}}/>
      <div className="mm-line"><span>{image||editing.picture?"Custom picture":"Satisfactory artwork"}</span>
        <button type="button" onClick={()=>fileInput.current?.click()}>Change</button>
        <button type="button" disabled={!editing.picture&&!image} onClick={()=>{setImage(undefined);setEditing({...editing,picture:""});}}>Reset</button>
      </div>
      <label>Name<input autoFocus required maxLength={60} value={editing.name} onChange={e=>setEditing({...editing,name:e.target.value})}/></label>
      <label>Category<select value={editing.group} onChange={e=>setEditing({...editing,group:e.target.value})}>{library.groups.map(g=><option key={g.id} value={g.id}>{g.name}</option>)}</select></label>
      {error && <p>{error}</p>}
      <div className="mm-line"><button type="button" onClick={()=>setEditing(undefined)}>Cancel</button><button className="primary-action" disabled={!!busy||!editing.name.trim()}>Save profile</button></div>
    </form></Modal>}
    {category && <Modal close={()=>setCategory(undefined)}><form onSubmit={async e=>{
      e.preventDefault();
      const item = {...category,name:category.name.trim()};
      if (!item.name) return;
      const groups = library.groups.some(g=>g.id===item.id)?library.groups.map(g=>g.id===item.id?item:g):[...library.groups,item];
      if (await save({...library,groups})) setCategory(undefined);
    }}>
      <h2>Category name</h2>
      <input autoFocus required maxLength={40} value={category.name} onChange={e=>setCategory({...category,name:e.target.value})}/>
      <div className="mm-line"><button type="button" onClick={()=>setCategory(undefined)}>Cancel</button><button disabled={!!busy||!category.name.trim()}>Save</button></div>
    </form></Modal>}
    {dialog && <Modal close={()=>setDialog(undefined)}>
      <h2>{dialog.title}</h2>{dialog.body}
      <div className="mm-line">{dialog.button!=="Done" && <button onClick={()=>setDialog(undefined)}>Cancel</button>}<button className="primary-action" onClick={()=>{setDialog(undefined);dialog.action();}}>{dialog.button}</button></div>
    </Modal>}
  </div>;
}
