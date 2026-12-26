const pi = Math.PI, S = Math.sin, C = Math.cos;
type Brush = Pick<CanvasRenderingContext2D, "globalAlpha" | "globalCompositeOperation" | "arc" | "fill" | "beginPath">;
export const STAGES = ["Thinking", "Research", "Tools", "Approval", "Writing", "Done"] as const;
export type Stage = typeof STAGES[number];
export type MotionStyle = ReturnType<typeof activity>;

export function stageFor(waiting: boolean, status: string, activity?: string | null): Stage {
  if (waiting) return "Approval";
  // Phone chat includes the agent name in phase labels ("Alfred is writing…").
  // Match only the whole phase suffix so names and tool descriptions stay intact.
  const phase = / is (thinking|writing|working|planning)(?:…|\.\.\.)?$/i.exec(status)?.[1] ?? status;
  if (/^writing\b/i.test(phase)) return "Writing";
  if (/^(planning|curating)\b/i.test(phase)) return "Thinking";
  const task = activity?.trim() || phase;
  if (/^(read|search|research|brows|look|inspect|fetch|explor|find|review|scann)/i.test(task)) return "Research";
  if (activity?.trim() || /^(working\b|run|execut|test|edit|build|install|apply|call|updat|us[ie])/i.test(phase)) return "Tools";
  return "Thinking";
}

export function activity(stage: Stage,time:number){
 const s=Math.max(0,time),decay=Math.exp(-s*.58)
 const bell=(x:number,w:number)=>Math.exp(-(((s%2.48-x)/w)**2))
 const beat=bell(.44,.145)+.64*bell(.81,.175)
 const smooth=(x:number)=>{x=Math.min(1,Math.max(0,x));return x*x*(3-2*x)}
 const close=smooth((s-.27)/1.02)
 const rise=Math.sin(Math.min(pi,s*pi/.49))
 const profiles=[
  [1,1,1,1,0],
  [.94,1,1.09,1,1],
  [1.95,.97+.029*S(7*s),1.42+.19*C(7*s),1,0],
  [.085,.81+.19*beat,.74+.86*beat,1,0],
  [.19+.92*decay,.84+.16*decay, .72+.42*decay,1,0],
  [.32*(1-close),(.92+.078*rise)*(1-.87*close),1.26,1-close,0]
 ]
 const [rate,scale,light,opacity,scan]=profiles[STAGES.indexOf(stage)]
 return {rate,scale,light,opacity,scan}
}
// Apply the moving research highlight to projected dots. Compositing passes
// use exactly the same radii for the terminal logo and keep their full masks.
export function particleBrush(ctx:CanvasRenderingContext2D,style:MotionStyle,scanPhase:number):Brush{
 const {scale,light,opacity,scan}=style
 let alpha=1
 return {
  set globalCompositeOperation(op: GlobalCompositeOperation){ctx.globalCompositeOperation=op},
  set globalAlpha(value: number){alpha=value},
  beginPath(){ctx.beginPath()},
  arc(x:number,y:number,r:number,a:number,b:number){
   const mask=ctx.globalCompositeOperation==='destination-out'
   const wave=scan*((1+C((x*.62+y*.78)*.058-scanPhase))*.5)**6
   const bright=light*(1-.38*scan)+wave*1.53
   const grow=1+.27*wave+.20*(light-1)
   ctx.globalAlpha=mask?1:Math.max(0,Math.min(1,alpha*bright+.26*wave))*opacity
   ctx.arc(72+(x-72)*scale,72+(y-72)*scale,r*scale*grow,a,b)
  },
  fill(){ctx.fill()}
 }
}


export function drawParticles(ctx:Brush,k:number,t:number,small:boolean){
const render=k===5||k===13?drawCosmos:k<12?drawExtra:k===12?drawNetwork:k===14||k===16?drawGeometry:drawBloom
render(ctx,k,t,small)
}
// Four additional glyphs in the shared 144-unit canvas. Time is in seconds.
function drawExtra(ctx:Brush,k:number,t:number,small:boolean=false){
  const {sin:S,cos:C,PI}=Math, tau=2*PI, beat=t*tau/3.5145
  const breath=C(2*beat-.9), scale=1+.049*breath
  function dot(x:number,y:number,r:number,a:number){
    ctx.globalAlpha=Math.max(0,Math.min(1,a*(small?1.18:1)))
    ctx.beginPath()
    ctx.arc(72+x,72+y,r*(small?1.045:1),0,tau)
    ctx.fill()
  }
  if(k===8){
    // Atom: three tilted orbit planes, each carrying a bright electron.
    for(let j=0;j<3;j++){
      const axis=j*PI/3+.16*S(.52*beat), ca=C(axis), sa=S(axis)
      const e=beat*(1.38+j*.12)+j*2.22
      for(let i=0;i<28;i++){
        const q=i*tau/28+e, x=C(q), z=S(q)
        const reach=(55.8+2*C(beat+j+2*q))*scale
        const u=reach*x, v=reach*z*(.34+.041*S(beat+j*2))
        const spark=(.5+.5*C(q-e))**16
        dot(u*ca-v*sa,u*sa+v*ca,2.94+.62*z+1.65*spark+(i===0?1.6:0),.40+.22*z+.46*spark+(i===0 ? .22 : 0))
      }
    }
    dot(0,0,6.5+1.4*breath,.86+.12*breath)
  }else if(k===9){
    // Infinity: a continuous figure eight with a moving crest on each loop.
    const lean=.12*S(.6*beat), ca=C(lean), sa=S(lean)
    for(let i=0;i<46;i++){
      const u=i*tau/46+beat*.76,q=u-.095*S(2*u)
      const z=C(q), g=(.5+.5*C(2*q-2.3*beat))**6
      const x=56.2*scale*S(q), y=(27.5+2.6*S(beat+q))*S(2*q)*scale
      const front=.5+.5*z
      dot(x*ca-y*sa,x*sa+y*ca,2.82+1.30*front+2.29*g,.22+.4*front+.45*g)
    }
  }else if(k===10){
    // Black hole: material spirals inward, disappearing at the photon ring.
    for(let j=0;j<3;j++)for(let i=0;i<23;i++){
      const f=i/23+.225*beat/tau, age=f-Math.floor(f)
      const q=j*tau/3+.63*beat+3.6*age+1.13*age*age
      const r=(58-40*age+1.5*S(beat+2*q))*scale
      const z=.5+.5*S(q), g=(.5+.5*C(q-1.7*beat))**5
      const envelope=Math.min(1,age*10,(1-age)*10)
      dot(r*C(q),r*S(q)*.93,2.48+1.1*z+1.4*g+.65*age,envelope*(.15+.40*age+.18*z+.25*g))
    }
    for(let i=0;i<16;i++){
      const q=i*tau/16+beat,r=17.3+1.2*breath,g=(.5+.5*C(q-beat*1.6))**3
      dot(r*C(q),r*S(q)*.93,2.5+1.15*g,.54+.46*g)
    }
  }else if(k===11){
    // DNA sphere: two intertwined pole-to-pole strands with paired crossbars.
    const turn=.65*beat, lean=.39+.14*S(.51*beat), ca=C(lean), sa=S(lean)
    function project(x:number,y:number,z:number,strength:number,g:number){
      const f=.5+.5*z, r=(54+1.6*S(beat+3*y))*scale
      dot(r*(x*ca-y*sa),r*(x*sa+y*ca),strength*(2.85+2*f+1.62*g),strength*(.20+.49*f+.29*g))
    }
    for(let i=0;i<36;i++){
      const q=i*tau/36+.22*beat
      project(C(q),S(q),-.45,.69,0)
    }
    for(let i=0;i<=48;i++){
      const y=i/24-1,radius=Math.sqrt(1-y*y),q=turn+3.82*y
      const x=radius*C(q), z=radius*S(q)
      if(i>=4&&i<=44&&i%5===4){
        const n=Math.round(radius*6)
        for(let j=1;j<n;j++){
          const w=2*j/n-1
          project(w*x,y,w*z,.72,.13)
        }
      }
      for(const s of [-1,1]){
        if(s===1&&(i===0||i===48))continue
        const g=(.5+.5*C(beat-3.8*y+s*1.1))**4
        project(s*x,y,s*z,.99,g)
      }
    }
  }
}

// A drifting network. Its impulses hop across two paths, lighting up connected nodes.
function drawNetwork(ctx:Brush,_k:number,t:number,small:boolean){
 const tau=2*Math.PI, beat=t*tau/3.5145, sin=Math.sin, cos=Math.cos
 const anchors=[[-47,-17],[-43,24],[-15,-48],[-16,-4],[-11,44],[15,-24],[18,17],[39,-40],[50,1],[41,36]]
 const links=[[0,1],[0,2],[0,3],[1,3],[1,4],[2,3],[2,5],[3,4],[3,5],[3,6],[4,6],[5,6],[5,7],[5,8],[6,8],[6,9],[7,8],[8,9]]
 const nodes=anchors.map(([x,y],i)=>{
  const a=beat*.87+i*2.4, f=.963+.048*sin(2*beat-.033*x)
  return [x*f+3.8*cos(a),y*f+4.6*sin(.82*a),.5+.5*sin(a),0]
 })
 function dot(x:number,y:number,r:number,alpha:number){
  ctx.globalAlpha=Math.min(1,alpha*(small?1.18:1))
  ctx.beginPath()
  ctx.arc(x+72,y+72,r,0,tau)
  ctx.fill()
 }
 function at(a:number[],b:number[],u:number,r:number,alpha:number){
  dot(a[0]+(b[0]-a[0])*u,a[1]+(b[1]-a[1])*u,r,alpha)
 }
 for(const [a,b] of links){
  const A=nodes[a],B=nodes[b],count=Math.round(Math.hypot(B[0]-A[0],B[1]-A[1])/7)
  for(let j=1;j<count;j++)at(A,B,j/count,1.64,.20+.10*(A[2]+B[2]))
 }
 function signal(path:number[],clock:number){
  const n=Math.floor(clock), u=clock-n
  const a=nodes[path[n%path.length]],b=nodes[path[(n+1)%path.length]]
  a[3]=Math.max(a[3],(1-u)**3)
  b[3]=Math.max(b[3],u**3)
  for(let j=2;j>=0;j--)if(u>=j*.15)at(a,b,u-j*.15,3.36-j*.72,1-j*.31)
 }
 signal([0,2,5,8,9,6,3,1],t*2.64)
 signal([4,1,3,6,8,7,5,3],t*2.22+.54)
 for(const [x,y,d,charge] of nodes){
  const r=4.8+1.3*d+1.65*charge
  dot(x,y,r+2.45,.11+.2*charge)
  dot(x,y,r,.58+.25*d+.4*charge)
 }
}


// Celestial indicators. Coordinates are in the shared 144-unit canvas.
function drawCosmos(ctx:Brush,k:number,t:number,small:boolean=false){
  const {sin:S,cos:C,PI}=Math, tau=2*PI, beat=t*tau/3.5145
  function dot(x:number,y:number,r:number,a:number){
    ctx.globalAlpha=Math.max(0,Math.min(1,a*(small?1.15:1)))
    ctx.beginPath()
    ctx.arc(72+x,72+y,r*(small?1.04:1),0,tau)
    ctx.fill()
  }
  if(k===5){
    // Alternating rays, with a hot crest that travels out from the star.
    const flash=(.5+.5*C(beat*2-.5))**3
    dot(0,0,15+6*flash,.085+.06*flash)
    dot(0,0,9+5*flash,.17)
    dot(0,0,5.8+3.4*flash,.97)
    for(let j=0;j<16;j++){
      const theta=j*PI/8+.14*beat+.052*S(beat+j*1.57)
      const grow=.5+.5*S(beat*2-.9+.47*C(j*2.75+beat))
      const reach=(j%2?40:59)*(.71+.29*grow)
      const n=j%2?3:5
      for(let i=0;i<n;i++){
        const u=(i+1)/n
        const hot=(.5+.5*C(2*beat-3.6*u+.35*S(j*2.3)))**6
        const rad=9+(reach-9)*u, angle=theta+.03*u*S(beat*2+j)
        dot(rad*C(angle),rad*S(angle),3.5-1.3*u+1.8*hot,.68-.40*u+.55*hot)
      }
      const f=t*.74+j*.381966, age=f-Math.floor(f), d=22+40*age
      const a=theta+PI/16
      dot(d*C(a),d*S(a),2.3-.72*age,.65*S(PI*age))
    }
  }else if(k===13){
    // Tilted elliptical orbit. Hide the far arc behind the globe and
    // soften the globe along the near arc before drawing its bright rim.
    const tilt=-.47+.12*S(.58*beat),ca=C(tilt),sa=S(tilt)
    const open=.33+.07*C(.87*beat),up=Math.sqrt(1-open*open)
    const size=1+.043*C(2*beat-.9), globe=34.8*size, orbit=58.7*size
    const plot=(u:number,v:number,r:number,a:number)=>dot(u*ca-v*sa,u*sa+v*ca,r,a)
    function ring(front:boolean){
      for(let i=0;i<48;i++){
        const q=i*tau/48+beat*.74,z=S(q)
        if((z>0)!==front)continue
        const u=orbit*C(q),v=orbit*z*open
        const visibility=front?1:Math.min(1,Math.max(0,(Math.hypot(u,v)-globe-1)/6))
        if(!visibility)continue
        const shine=(.5+.5*C(q-beat*1.9))**9
        plot(u,v,2.96+.65*z+1.16*shine,visibility*(.53+.32*z+.27*shine))
      }
    }
    ring(false)
    for(let i=0;i<106;i++){
      const y=(i+.5)/53-1, rho=Math.sqrt(1-y*y), q=i*2.399963+beat*.68
      const x=rho*C(q),d=rho*S(q),z=d*up-y*open
      if(z<-.16)continue
      const u=globe*x,v=globe*(y*up+d*open)
      const near=open*Math.sqrt(orbit*orbit-u*u)
      const visible=Math.min(1,Math.max(0,(Math.abs(v-near)-2.7)/6.4))*Math.min(1,(z+.16)/.23)
      const light=.5+.5*(.71*z-.48*x-.49*y)
      const glint=(.5+.5*C(beat*2-y*7))**6
      plot(u,v,2.17+1.42*light+.73*glint,visible*(.19+.61*light+.16*glint))
    }
    ring(true)
  }
}


// Tesseract and Möbius strip. Coordinates are in the common 144-unit artboard.
function drawGeometry(ctx:Brush,k:number,t:number,small:boolean=false){
  const {sin:S,cos:C,PI}=Math, tau=2*PI, beat=t*tau/3.5145
  const pulse=C(2*beat-.9)
  function dot(x:number,y:number,r:number,light:number){
    ctx.globalAlpha=Math.min(1,Math.max(0,light*(small?1.16:1)))
    ctx.beginPath()
    ctx.arc(72+x,72+y,r*(small?1.05:1),0,tau)
    ctx.fill()
  }
  if(k===14){
    // Two rotating cube frames with eight animated corner-to-corner spokes.
    const corners=[], span=33.6+1.4*pulse
    for(let frame=0;frame<2;frame++){
      const yaw=.62+.39*beat+frame*.51*S(.85*beat)
      const pitch=.47+.17*S(.58*beat)-frame*.26*C(.9*beat)
      const roll=.09*S(.7*beat)+frame*.24*S(.83*beat)
      const side=span*(frame ? .46+.06*S(beat):1)
      for(let i=0;i<8;i++){
        const x=i&1?side:-side,y=i&2?side:-side,z=i&4?side:-side
        const u=x*C(yaw)+z*S(yaw),v=z*C(yaw)-x*S(yaw)
        const h=y*C(pitch)-v*S(pitch),d=y*S(pitch)+v*C(pitch)
        corners.push([u*C(roll)-h*S(roll),u*S(roll)+h*C(roll),d])
      }
    }
    function mark(x:number,y:number,z:number,inner:boolean,spoke:boolean,vertex:boolean){
      const f=1/(1-z/370),front=.5+.5*z/(inner?32:61)
      const shine=(.5+.5*C(beat*1.9-.058*x+.042*y-.03*z))**5
      const light=.11+.55*front*front+.23*shine+(inner ? .10:.055)
      dot(f*x,f*y,(vertex?3.3:spoke?1.68:1.94)+.92*front+.82*shine,
          vertex?light+.21:spoke ? .7*light:light)
    }
    for(let i=0;i<16;i++){
      const [x,y,z]=corners[i]
      mark(x,y,z,i>=8,false,true)
      for(const bit of [1,2,4,8]){
        if(i&bit)continue
        const [X,Y,Z]=corners[i|bit], n=bit===8?4:i<8?8:4
        for(let j=1;j<n;j++){
          const u=j/n
          mark(x+(X-x)*u,y+(Y-y)*u,z+(Z-z)*u,i>=8,bit===8,false)
        }
      }
    }
  }else if(k===16){
    // The half-twist joins opposite edges after one revolution.
    const tilt=.8+.14*C(.58*beat),roll=-.42+.23*S(.63*beat)
    const scale=1+.042*pulse
    for(let i=0;i<40;i++){
      const a=tau*i/40+.68*beat,twist=.5*a-.55*beat+.32
      for(let lane=-1;lane<=1;lane++){
        const w=lane*(14.4+1.1*C(beat-2*a))
        const radial=43.1+w*C(twist)
        const x=radial*C(a), h=radial*S(a),v=w*S(twist)
        const y=h*C(tilt)-v*S(tilt),z=h*S(tilt)+v*C(tilt)
        const front=.5+.5*z/59, luster=(.5+.5*C(2*a-2.3*beat))**5
        const f=scale/(1-z/420)
        dot(f*(x*C(roll)-y*S(roll)),f*(y*C(roll)+x*S(roll)),
          (lane?2.28:1.66)+1.42*front+1.04*luster,
          (lane?1:.56)*(.18+.61*front+.30*luster))
      }
    }
  }
}


// Folded petals and recursively divided triangles, in 144-unit coordinates.
function drawBloom(ctx:Brush,k:number,t:number,small:boolean=false){
  const {sin:S,cos:C,PI}=Math, tau=2*PI, phase=t*tau/3.5145
  function dot(x:number,y:number,r:number,a:number){
    ctx.globalAlpha=Math.min(1,a*(small?1.14:1))
    ctx.beginPath()
    ctx.arc(72+x,72+y,r*(small?1.04:1),0,tau)
    ctx.fill()
  }
  if(k===15){
    // Three staggered rows hinge about one stem. Light travels up each petal.
    const base=38+2*S(phase)
    for(let j=-2;j<=2;j++){
      const layer=Math.abs(j)
      const open=.5+.5*C(phase-.44*layer)
      const angle=j*(.396+.159*open)
      const dx=S(angle),dy=-C(angle)
      const length=[91-7*open,76-4*open,60+3*open][layer]
      const width=[11+4*open,10+3*open,9+2*open][layer]
      const steps=11-2*layer
      for(let i=1;i<=steps;i++){
        const f=i/steps,w=width*S(PI*f)
        const light=(.5+.5*C(phase*2-5*f-layer*.62))**4
        for(let side=-1;side<=1;side+=2){
          if(side===1&&i===steps)continue
          const x=f*length*dx-w*side*dy,y=base+f*length*dy+w*side*dx
          const front=layer===0?1:side===Math.sign(j) ? .88 : .28
          dot(x,y,2.38+.71*front+1.24*light,.13+.46*front+.34*light)
        }
      }
    }
    dot(0,base,4.04+.58*C(phase*2),.88)
  }else if(k===17){
    // Each cluster splits into three copies. Fold each level on a slight delay.
    const turn=.23*phase
    function branch(x:number,y:number,level:number,angle:number){
      const q=phase-.69*level
      const radius=(.91+.09*C(q))*32/(2**level)
      for(let j=0;j<3;j++){
        const a=angle+j*tau/3
        const u=x+radius*S(a),v=y-radius*C(a)
        if(level<3)branch(u,v,level+1,angle+.16*S(q))
        else{
          const spark=(.5+.5*C(phase*2-.105*Math.hypot(u,v)-.45*j))**4
          dot(u,v,2.54+1.50*spark,.46+.48*spark)
        }
      }
    }
    branch(0,0,0,turn)
  }
}

