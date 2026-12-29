"""Each measurement uses a fresh child process and journal on the selected mount."""
import hashlib,http.server,json,pathlib,sys,subprocess,tempfile,threading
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
trials=0
def trial(name,rep,c,variant,n,warm,batch,budget,ram=False,delay=0,capacity=4):
    q=0 if variant=="base" else capacity
    global received,trials
    received=[]
    with tempfile.TemporaryDirectory(dir='/dev/shm' if ram else '.') as d:
        row=json.loads(subprocess.check_output([pathlib.Path(sys.argv[1])/('bench-'+variant),d,url,*map(str,[c,q,n,warm,batch,budget,delay])],text=True,timeout=90))
        keys=sorted(key for key,nsp in received if nsp==batch)
        assert len(keys)==len(received)==len(set(keys))==n+warm==row['verified']
        assert hashlib.sha256(('\n'.join(keys)).encode()).hexdigest()==row['ids']
        assert counts.setdefault((n,warm,batch),row['ids'])==row['ids']
        if (row['capacity'],row['delay_us'],row['verified']) != (q,delay,n+warm):
            raise ValueError("inconsistent benchmark workload")
        if (row['queue_p99_us'] is None) != (variant=="base"):
            raise ValueError("missing or unexpected writer queue timings")
        trials+=1
        row.update(case=name,rep=rep,variant=variant,mount='tmpfs' if ram else 'disk')
        print('RESULT '+json.dumps(row,separators=(',',':')),flush=True)
cases=[
 ('direct1',1,384,32,1,0),
 ('direct8',8,512,32,1,0),
 ('direct32',32,512,32,1,0),
 ('batch8',8,256,32,8,0),
 ('aged8',8,256,1024,1,0),
 ('budget8',8,256,512,1,1),
 ('delay8',8,256,32,1,0,False,2000),
 ('tmpfs8',8,512,32,1,0,True)
]
import itertools
for rep,order in enumerate(itertools.permutations(['base','p0','p1'])):
    for name,c,*cfg in (cases[::-1] if rep%2 else cases):
        for version in order:
            if name == 'direct32' and version != 'base':
                for capacity in list(itertools.permutations((1,4,32)))[rep]:
                    trial(name,rep,c,version,*cfg,capacity=capacity)
            else:
                trial(name,rep,c,version,*cfg)
httpd.shutdown()
if trials != 168:
    raise ValueError(f"expected 168 spool trials, saw {trials}")
