/** Fragment shader of the effort lens: a camera lens in the brand colour whose blades open onto a reactor core.
 *  R size in CSS px · Q device pixels per CSS px · X depth (0 = shallowest level, 4 = deepest; below 0 closes) ·
 *  I selected level and N number of levels on the engraved scale · M pointer (-1..1) · K dark theme · B ring colour. */
export const EFFORT_LENS_VERTEX = "attribute vec2 a;void main(){gl_Position=vec4(a,0,1);}";
export const EFFORT_LENS_FRAGMENT = `
precision highp float;
uniform vec2 R,M;
uniform float X,Q,K,I,N;
uniform vec3 B;
const float PI=3.14159265,TAU=6.2831853;
float h1(vec2 p){
  p=fract(p*vec2(123.34,456.21));
  p+=dot(p,p+45.32);
  return fract(p.x*p.y);
}
float n1(float x){
  float i=floor(x),f=fract(x);
  f=f*f*(3.-2.*f);
  return mix(h1(vec2(i,1.)),h1(vec2(i+1.,1.)),f);
}
float opening(){
  return clamp(.105+.128*X,-.01,.69);
}
// two soft boxes reflected around a turned metal ring
float turned(float a,float l){
  float c=cos(a-l),d=cos(a-l-2.5);
  return .10+.95*pow(max(c,0.),9.)+.42*pow(max(d,0.),12.)+.20*pow(max(-c,0.),5.);
}
void main(){
  vec2 p=(gl_FragCoord.xy/Q-.5*R)/(R.y*.5)*1.17;
  float r=length(p),a=atan(p.y,p.x),px=1.17/(R.y*.5*Q);
  float la=2.15+M.x*.55,op=opening(),pw=clamp((X+.4)/4.4,0.,1.);
  vec3 ice=mix(vec3(.30,.74,1.),vec3(.46,.86,1.),pw),gold=vec3(1.,.74,.36);
  vec4 o=vec4(0.);
  vec2 sp=p-vec2(0.,-.07);
  float sh=smoothstep(1.10,.90,length(sp));
  o=vec4(0.,0.,0.,sh*(K>.5?.45:.30));
  float bl=exp(-max(r-1.,0.)*13.)*smoothstep(1.17,1.02,r)*pw*pw*.30;
  o=vec4(ice*bl+o.rgb*(1.-bl),max(o.a,bl));
  vec3 c=vec3(0.);
  if(r<1.02){
    // knurled focus ring, turns with the level
    float ka=a+X*.42,kn=fract(ka/TAU*72.)-.5,groove=smoothstep(.16,.30,abs(kn)),kl=turned(a+kn*.9,la);
    vec3 ring=B*B*.30+B*kl*mix(.92,.26,groove)+vec3(1.,.80,.66)*pow(clamp(kl,0.,1.3),3.)*.42*(1.-groove);
    ring*=smoothstep(1.,.965,r)*.75+.25;
    ring*=.6+.4*smoothstep(.862,.89,r);
    c=ring;
    // polished chamfers either side
    float e1=exp(-pow((r-.988)/.0085,2.)),e2=exp(-pow((r-.862)/.0075,2.));
    c+=mix(B,vec3(1.,.85,.7),.6)*e1*turned(a,la)*.8;
    c=mix(c,gold*(.28+1.05*turned(a+PI*.96,la)),smoothstep(.013,.008,abs(r-.862)));
    // engraved scale
    if(r<.849){
      float b=turned(a,la+.35);
      c=vec3(.040,.042,.050)+vec3(.13,.135,.155)*b*(.8+.2*n1(r*900.));
      float gap=1.2/max(N-1.,1.);
      float s=(a-PI*.5)/-gap+(N-1.)*.5;
      float near=clamp(floor(s+.5),0.,N-1.);
      float da=abs(s-near)*gap*r;
      float major=smoothstep(.0085+px,.0085-px*.5,da)*smoothstep(.755,.765,r)*smoothstep(.832,.822,r);
      float s4=(a-PI*.5)/-.075,dm=abs(s4-floor(s4+.5))*.075*r;
      float minor=smoothstep(.004+px,.004-px*.5,dm)*smoothstep(.785,.793,r)*smoothstep(.820,.812,r)*step(abs(s4),8.2);
      float on=smoothstep(.75,.25,abs(near-I));
      c=mix(c,vec3(.60,.49,.32),minor*.6);
      c=mix(c,mix(vec3(.80,.66,.42),vec3(.80,.97,1.),on),major);
      c+=vec3(.25,.75,1.)*exp(-da*da*700.)*exp(-pow((r-.795)/.05,2.))*on*.45;
    }
    // step down into the barrel
    float wl=smoothstep(.742,.725,r);
    if(r<.745){
      vec3 w=vec3(.022,.023,.028);
      float Rb=1.02,e=Rb-op,best=-1.,own=0.,nx=9.,dop=-9.;
      vec2 oc=vec2(0.);
      float tw=1.25*op+.35;
      float prev=0.;
      for(int i=0;i<9;i++){
        float q=float(i)*TAU/9.+tw,q2=q+TAU/9.;
        vec2 c0=e*vec2(cos(q),sin(q)),c1=e*vec2(cos(q2),sin(q2));
        float d0=length(p-c0)-Rb,d1=length(p-c1)-Rb;
        dop=max(dop,d0);
        if(d0>0.&&d1<=0.){
          best=float(i);
          own=d0;
          nx=-d1;
          oc=c0;
        }
      }
      // light behind the blades
      float pwr=.62+.38*pw,seg=abs(fract(a/TAU*10.+.25)-.5)*TAU/10.*r;
      vec3 li=vec3(.010,.045,.085)+ice*.30*exp(-r*r*5.)*pwr;
      float coil=smoothstep(.300,.315,r)*smoothstep(.505,.490,r)*smoothstep(.026,.040,seg);
      float wind=.80+.20*smoothstep(-.3,.3,cos(r*150.));
      li=mix(li,mix(vec3(.80,.97,1.),ice,smoothstep(.0,.095,abs(r-.40)))*wind*(.80+.35*pw),coil);
      float bar=smoothstep(.29,.31,r)*smoothstep(.52,.50,r)*smoothstep(.024,.012,seg);
      li=mix(li,gold*(.20+.55*turned(a,la)),bar*.85);
      li+=vec3(.70,.94,1.)*(smoothstep(.012,.003,abs(r-.245))*.75+smoothstep(.010,.003,abs(r-.565))*.60)*pwr;
      li=mix(li,vec3(.97,.995,1.),smoothstep(.185,.135,r));
      li+=vec3(.55,.88,1.)*(exp(-max(r-.15,0.)*15.)*.55+exp(-pow((r-.40)/.12,2.))*.16)*pwr;
      li*=1.-.62*smoothstep(-.06,0.,dop);
      vec3 bcol=w;
      if(best>=0.){
        vec2 q=p-oc;
        float ba=atan(q.y,q.x),rr=length(q);
        float an=pow(.5+.5*cos(2.*(ba-la-.55)),3.5)*.75+pow(max(cos(ba-la+1.0),0.),16.)*.55;
        float br=.86+.28*(n1(rr*520.)*.6+n1(rr*1300.+best*9.)*.4);
        bcol=(vec3(.058,.061,.074)+vec3(.27,.285,.335)*an)*br;
        bcol*=.93+.14*h1(vec2(best,4.));
        bcol*=1.-.80*exp(-nx/.030)-.12*exp(-nx/.12);
        bcol+=gold*exp(-own/.0065)*(.22+.75*an);
        bcol+=ice*exp(-max(dop,0.)/(.030+.075*pw))*(.20+.55*pw)*(.55+.45*exp(-own/.03));
        bcol+=vec3(.30,.75,1.)*exp(-nx/.010)*exp(-max(dop,0.)/.16)*.22*pw;
      }
      float inA=smoothstep(px,-px,dop);
      w=mix(bcol,li,inA);
      w*=1.-.78*smoothstep(.60,.742,r)*(.72+.28*sin(a-la+PI));
      c=mix(c,w,wl);
      // coated front element
      vec2 g=p/.742;
      float gl=length(g);
      vec2 lp=vec2(cos(la),sin(la));
      vec2 hp=g-lp*.50-M*.07;
      hp=mat2(lp.x,-lp.y,lp.y,lp.x)*hp;
      hp.x+=hp.y*hp.y*.62;
      float win=smoothstep(.17,.13,abs(hp.x))*smoothstep(.50,.38,abs(hp.y));
      win*=.55+.45*smoothstep(-.15,.15,hp.x);
      win*=1.-.75*smoothstep(.012,.0,abs(hp.y)-.004);
      c+=vec3(.80,.88,1.)*win*.125*wl;
      float cr=smoothstep(.72,.97,gl)*smoothstep(1.,.97,gl);
      float dn=max(dot(normalize(g+1e-5),-lp),0.);
      c+=mix(vec3(.75,.12,.22),vec3(.25,.45,1.),smoothstep(.80,.97,gl))*cr*pow(dn,2.2)*.42*wl;
      vec2 g2=g+lp*(.56)+M*.10;
      c+=vec3(.45,.75,1.)*smoothstep(.085,.05,length(g2))*.10*wl;
      c+=vec3(1.,.45,.30)*smoothstep(.05,.02,length(g2-lp*.16))*.13*wl;
      c+=ice*exp(-r*r*3.2)*pw*pw*.16*(1.-inA)*wl;
    }
    float edge=exp(-pow((r-.742)/.006,2.));
    c+=gold*edge*turned(a+PI,la)*.80;
    c+=(h1(gl_FragCoord.xy)-.5)*.010;
    c=clamp(c,0.,1.);
    float A=smoothstep(1.+px,1.-px,r);
    o=vec4(c*A+o.rgb*(1.-A),A+o.a*(1.-A));
  }
  gl_FragColor=o;
}
`;
