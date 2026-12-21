"""Run only on a fresh isolated display, with Openbox and python-xlib."""
import subprocess as sp
import os, tempfile, time
from pathlib import Path
import Xlib.protocol.event
from Xlib import display, X, Xatom
from Xlib.ext import xtest

d = display.Display()
root = d.screen().root
atom = d.intern_atom
assert not root.get_full_property(atom('_NET_CLIENT_LIST'), 0).value, 'use an empty test display'
assert not d.get_selection_owner(atom('_NET_SYSTEM_TRAY_S0')), 'test needs an empty tray selection'
exe = os.getenv('XSTAGE_BIN', str(Path(__file__).resolve().parents[1] / 'target/debug/xstage'))
env = dict(os.environ, XSTAGE_STATE_DIR=tempfile.mkdtemp())
def run(*args):
    return sp.check_output([exe, *args], env=env, text=True, timeout=4).strip()
def status(expected):
    time.sleep(.5)
    result = run('--status')
    assert result == expected, (expected, result)
def click(x,y,drag=0,wait=.65):
    xtest.fake_input(d,X.MotionNotify,x=x,y=y)
    xtest.fake_input(d,X.ButtonPress,1)
    if drag:
        xtest.fake_input(d,X.MotionNotify,x=x+drag,y=y)
    xtest.fake_input(d,X.ButtonRelease,1)
    d.sync()
    time.sleep(wait)

def carry(w,x,y,wait=.9):
    """Drag a window by its title until the pointer is there."""
    frame=w.query_tree().parent
    while frame.query_tree().parent.id!=root.id:
        frame=frame.query_tree().parent
    f=frame.get_geometry()
    left,top=f.x+f.width//2,f.y+8
    xtest.fake_input(d,X.MotionNotify,x=left,y=top)
    xtest.fake_input(d,X.ButtonPress,1)
    d.sync()
    time.sleep(.1)
    for i in range(1,11):
        xtest.fake_input(d,X.MotionNotify,x=left+(x-left)*i//10,y=top+(y-top)*i//10)
        d.sync()
        time.sleep(.03)
    time.sleep(.1)
    xtest.fake_input(d,X.ButtonRelease,1)
    d.sync()
    time.sleep(wait)

def window(x,y,width,height,color,override=False):
    return root.create_window(x,y,width,height,0,X.CopyFromParent,
        X.InputOutput,X.CopyFromParent,background_pixel=color,override_redirect=override)

def app(name,x,color):
    w=window(x,250,310,285,color)
    w.set_wm_name(name)
    w.set_wm_class(name.lower(),name)
    if name=='Editor':
        pix=root.create_pixmap(32,32,d.screen().root_depth)
        pix.fill_rectangle(pix.create_gc(foreground=color),0,0,32,32)
        w.set_wm_hints(flags=4,icon_pixmap=pix)
    else:
        w.change_property(atom('_NET_WM_ICON'),Xatom.CARDINAL,32,[32,32]+[0xff000000|color]*1024)
    w.change_property(atom('_NET_WM_ICON_GEOMETRY'),Xatom.CARDINAL,32,[500,960,48,48])
    w.map()
    d.sync()
    time.sleep(.22)
    return w
def shown(w):
    return w.get_attributes().map_state==X.IsViewable
def cards():
    return [w for w in root.query_tree().children if shown(w) and w.get_wm_name()=='XStage']
def tray_host():
    tray=window(8,8,32,32,0,True)
    tray.set_selection_owner(atom('_NET_SYSTEM_TRAY_S0'),X.CurrentTime)
    tray.map()
    d.sync()
    return tray
def dock(tray):
    deadline=time.monotonic()+3
    while time.monotonic()<deadline:
        while d.pending_events():
            e=d.next_event()
            if e.type==X.ClientMessage and e.client_type==atom('_NET_SYSTEM_TRAY_OPCODE'):
                icon=d.create_resource_object('window',e.data[1][2])
                icon.reparent(tray,0,0)
                icon.map()
                d.sync()
                time.sleep(.12)
                return icon
        time.sleep(.03)
    raise RuntimeError('No dock message')

tray=tray_host()
a=app('Editor',215,0x4583ca)
b=app('Console',590,0x72549c)
c=app('Browser',940,0x369577)
assert root.get_full_property(atom('_NET_ACTIVE_WINDOW'),0).value[0]==c.id
# Put Browser exactly over Console. Editor remains visible.
for w,left in [(a,250),(b,680),(c,680)]:
    w.configure(x=left,y=260)
d.sync()
time.sleep(.4)
coords=[root.translate_coords(w,0,0) for w in [a,b,c]]
assert (coords[1].x,coords[1].y)==(coords[2].x,coords[2].y)
start=time.monotonic()
p=sp.Popen([exe],env=env)
try:
    icon=dock(tray)
    status('Enabled')
    assert icon.get_wm_class()==('xstage','XStage')
    assert icon.get_wm_name()=='Enabled'
    assert icon.get_full_property(Xatom.WM_COMMAND,0).value==os.fsencode(exe)+b'\0'
    assert [shown(w) for w in [a,b,c]]==[False,False,True]
    assert len(cards())==2
    def pixel(w,x,y):
        return hex(int.from_bytes(w.get_image(x,y,1,1,X.ZPixmap,0xffffffff).data[:3], 'little'))
    samples={pixel(w,18,112):pixel(w,80,40) for w in cards()}
    print('icon -> preview RGB, Console is covered', samples,flush=True)
    assert samples['0x4583ca']=='0x4583ca'
    assert '0x72549c' in samples
    if os.getenv('EXPECT_OCCLUDED'):
        assert samples['0x72549c']=='0x72549c'
    run()
    status('Enabled')
    click(20,20)
    status('Disabled')
    assert icon.get_wm_name()=='Disabled' and all(map(shown,[a,b,c]))
    click(20,20)
    status('Enabled')
    assert len(cards())==2
    first=min(cards(),key=lambda w:w.get_geometry().y)
    before=[shown(w) for w in [a,b,c]]
    click(65,first.get_geometry().y+46,wait=.045)
    def reveals():
        return [w for w in root.query_tree().children if w.get_wm_name()=='XStage reveal']
    overlay,=reveals()
    g=overlay.get_geometry()
    if g.depth==32:
        # See-through: pictures move within a window as large as the screen.
        size=root.get_geometry()
        assert (g.x,g.y,g.width,g.height)==(0,0,size.width,size.height)
        time.sleep(.055)
    else:
        time.sleep(.055)
        assert g.width<overlay.get_geometry().width<=310
    def origin(w):
        return list(w.get_full_property(atom('_NET_WM_ICON_GEOMETRY'),Xatom.CARDINAL).value)
    # There when the picture arrives, which takes longer without a GPU.
    deadline=time.monotonic()+2
    while not any(origin(w)[0]<190 for w in [a,b,c]):
        assert time.monotonic()<deadline,'no stage origin'
        time.sleep(.01)
    time.sleep(.6)
    assert all(origin(w)==[500,960,48,48] for w in [a,b,c])
    print('PASS stage origin and dock hint restoration',flush=True)
    # One window is kept for all reveals, off the screen between them.
    parked=reveals()
    assert [w.id for w in parked]==[overlay.id]
    g=parked[0].get_geometry()
    assert g.x+g.width<=0 and g.y+g.height<=0,(g.x,g.y,g.width,g.height)
    assert all((w.get_geometry().width,w.get_geometry().height)==(310,285) for w in [a,b,c])
    print('PASS expanding preview, cleanup and client sizes',flush=True)
    after=[shown(w) for w in [a,b,c]]
    assert after!=before and sum(after)==1,(before,after)
    click(65,cards()[0].get_geometry().y+46,240)
    assert sum(map(shown,[a,b,c]))==2 and len(cards())==1
    print('PASS tray, grace, switching, pull from scene',flush=True)
    # Windows dragged onto the cards go back among them.
    def place(w):
        p=root.translate_coords(w,0,0)
        return p.x,p.y
    def middle(card):
        return card.get_geometry().y+70
    moved,other=[w for w in [a,b,c] if shown(w)]
    home=place(moved)
    carry(moved,600,500)
    assert shown(moved) and place(moved)!=home,'a drag elsewhere is only a move'
    home=place(moved)
    carry(moved,90,30)
    assert not shown(moved) and shown(other) and len(cards())==2
    first=min(cards(),key=lambda w:w.get_geometry().y)
    click(65,first.get_geometry().y+80,240)
    assert shown(moved) and shown(other) and len(cards())==1
    assert place(moved)==home,(place(moved),home)
    carry(moved,90,middle(cards()[0]))
    assert not shown(moved) and shown(other) and len(cards())==1,'joins the scene of the card'
    carry(other,90,30)
    assert not any(map(shown,[a,b,c])) and len(cards())==2,'the last one leaves an empty screen'
    first=min(cards(),key=lambda w:w.get_geometry().y)
    click(65,first.get_geometry().y+80)
    assert shown(other) and len(cards())==1
    click(65,cards()[0].get_geometry().y+80,240)
    assert shown(moved) and shown(other) and len(cards())==1
    print('PASS drag onto the cards and back',flush=True)
    # Native minimize of one group member should create a separate card.
    member=next(w for w in [a,b,c] if shown(w))
    event=Xlib.protocol.event.ClientMessage(window=member,client_type=atom('WM_CHANGE_STATE'),data=(32,[3,0,0,0,0]))
    root.send_event(event,event_mask=X.SubstructureRedirectMask|X.SubstructureNotifyMask)
    d.sync()
    time.sleep(1)
    assert not shown(member) and len(cards())==2
    first=min(cards(),key=lambda w:w.get_geometry().y)
    click(65,first.get_geometry().y+46)
    assert shown(member) and sum(map(shown,[a,b,c]))==1
    member.configure(x=15,y=250)
    xtest.fake_input(d,X.MotionNotify,x=620,y=400)
    d.sync()
    time.sleep(1.3)
    assert all(w.get_geometry().x<0 for w in cards())
    xtest.fake_input(d,X.MotionNotify,x=1,y=400)
    d.sync()
    time.sleep(.6)
    assert all(w.get_geometry().x>=0 for w in cards())
    print('PASS native minimize, MRU, overlap and edge reveal',flush=True)
    time.sleep(max(0,start+15.3-time.monotonic()))
    run()
    status('Disabled')
    assert all(map(shown,[a,b,c]))
    run('--quit')
    assert p.wait(3)==0
    p=sp.Popen([exe],env=env)
    icon=dock(tray)
    status('Disabled')
    assert icon.get_wm_name()=='Disabled'
    run('--toggle')
    status('Enabled')
    run('--quit')
    assert p.wait(3)==0
    time.sleep(.3)
    assert all(map(shown,[a,b,c]))
    print('PASS late relaunch, persistence, toggle, quit, restore')
finally:
    if p.poll() is None:
        p.terminate()
        p.wait(3)
    d.close()
