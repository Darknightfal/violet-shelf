import remarkGfm from "remark-gfm";
import rehypeRaw from "rehype-raw";
import rehypeSanitize from "rehype-sanitize";
import Markdown from "react-markdown";
import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";

const images = new Set(["storage.ficsit.app","i.imgur.com","img.shields.io","img.youtube.com","i.ytimg.com","raw.githubusercontent.com"]);

function webUrl(value: string) {
  try {
    const url = new URL(value);
    if (url.protocol === "https:" && !url.username && !url.password && !url.port) return url.href;
  } catch { }
  return "";
}

const schema = {
  tagNames: "p div span a img hr br h1 h2 h3 h4 h5 h6 strong b em i del s ul ol li blockquote pre code table thead tbody tr td th details summary sub sup".split(" "),
  attributes: { a:["href"], img:["src","alt","title"], td:["colSpan","rowSpan"], th:["colSpan","rowSpan"] },
  strip: ["script","style","iframe","object","template","svg","math","form"]
};

function ModImage({src,alt,title}: {src?:string;alt?:string;title?:string}) {
  const [failed,setFailed] = useState(false);
  if (!src) return null;
  const url = new URL(src);
  if (url.hostname === "github.com") {
    const match = url.pathname.match(/^\/(.+?\/.+?)\/(?:raw|blob)\/(.+)$/);
    if (match) {
      url.hostname = "raw.githubusercontent.com";
      url.pathname = "/" + match[1] + "/" + match[2];
    }
  }
  if (url.hostname === "imgur.com" && /^\/[\w-]+\.\w+$/.test(url.pathname)) url.hostname = "i.imgur.com";
  const label = title || (alt && alt.toLowerCase() !== "alt text" ? alt : "Mod image");
  if (failed || !images.has(url.hostname)) return <small>{label} unavailable</small>;
  return <img src={url.href} referrerPolicy="no-referrer" loading="lazy" alt={label} onError={()=>setFailed(true)}/>;
}

export default function ModDescription({text,fallback}: {text:string;fallback?:string}) {
  const [error,setError] = useState("");
  const markdown = text.trim() || fallback || "No description provided.";
  return <>
    {error && <p role="alert">{error}</p>}
    <Markdown remarkPlugins={[remarkGfm]} rehypePlugins={[rehypeRaw,[rehypeSanitize,schema]]} urlTransform={webUrl} components={{
      a: ({href, children}) => href ? <a href={href} title={href} onClick={event=>{
        event.preventDefault();
        setError("");
        void invoke("open_mod_link",{url:href}).catch(()=>setError("Could not open this link."));
      }} onAuxClick={event=>event.preventDefault()}>{children}</a> : <>{children}</>,
      img: ({src,alt,title}) => <ModImage src={typeof src==="string"?src:undefined} alt={alt} title={title}/>
    }}>{markdown}</Markdown>
  </>;
}
