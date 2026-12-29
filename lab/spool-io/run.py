"""Each measurement uses a fresh child process and journal on the selected mount."""
import hashlib,http.server,json,os,pathlib,socket,subprocess,tempfile,threading
class Receiver(http.server.BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    disable_nagle_algorithm=True
    def log_message(self,*args):pass
    def do_POST(self):
        assert self.path=='/v1/traces'
        request=json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        spans=request['resourceSpans'][0]['scopeSpans'][0]['spans']
        received.append((self.headers['Idempotency-Key'],len(spans)))
        self.send_response(200)
        self.send_header('Content-Type','application/json')
        self.send_header('Content-Length','2')
        self.end_headers()
        self.wfile.write(b'{}')
class Server(http.server.ThreadingHTTPServer):
    request_queue_size=128
httpd=Server(('127.0.0.1',0),Receiver)
threading.Thread(target=httpd.serve_forever,daemon=True).start()
url=f'http://127.0.0.1:{httpd.server_address[1]}/v1/traces'
counts={}
def trial(name,rep,c,q,n,warm,batch,delay,ram=False):
    global received
    received=[]
    with tempfile.TemporaryDirectory(dir='/dev/shm' if ram else '.') as d:
        row=json.loads(subprocess.check_output(['target/release/examples/spool_load',d,url,*map(str,[c,q,n,warm,batch,delay])],text=True,timeout=90))
        keys=sorted(key for key,nsp in received if nsp==batch)
        assert len(keys)==len(received)==len(set(keys))==n+warm==row['verified']
        assert hashlib.sha256(('\n'.join(keys)).encode()).hexdigest()==row['ids']
        assert counts.setdefault((n,warm,batch),row['ids'])==row['ids']
        row.update(case=name,rep=rep,mount='tmpfs' if ram else 'disk')
        print('RESULT '+json.dumps(row,separators=(',',':')),flush=True)
# case, lanes, capacities (0 means inline), measured requests, prefill, spans per request, delay per disk call, tmpfs
cases=[
 ('disk1',1,[0,4],512,32,1,0,False),
 ('disk8',8,[0,4],512,32,1,0,False),
 ('disk32',32,[0,1,4,32],512,32,1,0,False),
 ('batch8',8,[0,4],256,32,8,0,False),
 ('delay8',8,[0,4],256,32,1,2000,False),
 ('ram8',8,[0,4],512,32,1,0,True),
 ('aged8',8,[0,4],256,1024,1,0,False)
]
for rep in range(4):
    for name,c,qs,n,w,b,delay,ram in (cases[::-1] if rep%2 else cases):
        seq=qs[::-1] if rep%2 else qs
        if rep>1 and len(seq)==4:seq=seq[2:]+seq[:2]
        for q in seq:trial(name,rep,c,q,n,w,b,delay,ram)
httpd.shutdown()
