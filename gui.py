import copy, json, queue, threading, time, tkinter as tk
from tkinter import ttk, filedialog, messagebox
from pathlib import Path
import cv2
from PIL import Image, ImageTk
import backend as b
import wintransport as wt
from native_transport import NativeWindow
from roi_protocol import RoiFrame

ROOT=Path(__file__).resolve().parent
CFG=ROOT/'config.json'
DEFAULT_CFG=ROOT/'config.defaults.json'
LABELS={'top':'Верхний левый угол наклейки','bottom':'Нижний правый угол наклейки','buy':'Купить (первый лот)','confirm':'Подтвердить','update':'Обновить','cancel':'Назад / отмена','okey':'ОК','slot_height':'Шаг: выбрать Купить второго лота'}
LABELS.update({key+'_check': 'Проверка цвета: '+LABELS[key] for key in b.COLOR_KEYS})
PARAMS={'fast_mode':'Режим (0=обычный, 1=FAST, 2=TURBO)','slot_count':'Количество лотов','slot_height':'Высота строки','contours':'Порог контуров (строго >)','canny_low':'Canny: нижний порог','canny_high':'Canny: верхний порог','min_contour_area':'Мин. площадь контура','buy_color_max':'Цвет покупки (строго <)','confirm_color':'Цвет подтверждения','update_color':'Цвет обновления (справочно)' ,'cancel_color':'Цвет отмены','ok_color':'Цвет ОК','refresh_ms':'Интервал двойного обновления, мс (≥1000)','confirm_wait_ms':'Ожидание подтверждения, мс','confirm_clicks':'Кликов подтверждения','after_confirm_ms':'Пауза после подтверждения, мс','refresh_gap_ms':'Между обновлениями, мс','refresh_settle_ms':'После обновления, мс','max_attempts':'Лимит попыток (0 = до СТОП)'}

class App:
    def __init__(self,root):
        self.root=root; root.title('Sticker PC 4.0 Native — LDPlayer / Windows'); root.geometry('1250x800'); root.minsize(980,650)
        self.c=json.loads(DEFAULT_CFG.read_text(encoding='utf-8')); self.c.update(json.loads(CFG.read_text(encoding='utf-8')) if CFG.exists() else {});
        for k in b.CHECK_POINTS:self.c.setdefault(k,None)
        self.serial=tk.StringVar(); self.child=tk.StringVar(value='Auto (окно под точкой)')
        self.status=tk.StringVar(value='Выберите окно LDPlayer'); self.pixel=tk.StringVar(value='Наведите на изображение'); self.selected_text=tk.StringVar(value='Пиксель не выбран'); self.target=tk.StringVar(value='top'); self.zoom=tk.IntVar(value=16); self.freeze=tk.BooleanVar(value=False)
        self.calibrated_shape=None; self.latest=None; self.display=None; self.pending=None; self.lock=threading.Lock(); self.events=queue.Queue(); self.worker=None; self.stop=threading.Event(); self.mode=None; self.selected=None; self.hover=None; self.geometry=None; self.closing=False
        self.fields={}; self.buttons=[]; self.active_win=None; self.metrics_time=0; self.metrics_text=tk.StringVar(value="FPS: —")
        self.build(); root.after(50,self.poll); root.protocol('WM_DELETE_WINDOW',self.close); root.bind('<Escape>',lambda e:self.request_stop() if self.mode else None)
    def build(self):
        root=self.root; s=ttk.Style(); s.configure('Title.TLabel',font=('Segoe UI',15,'bold'))
        header=ttk.Frame(root,padding=10); header.pack(fill='x'); ttk.Label(header,text='Sticker PC 4.0 Native / Rust · D3D11 ROI',style='Title.TLabel').pack(anchor='w')
        line=ttk.Frame(header); line.pack(fill='x',pady=5)
        ttk.Label(line,text='Окно LDPlayer:').pack(side='left'); self.combo=ttk.Combobox(line,textvariable=self.serial,state='readonly',width=45); self.combo.pack(side='left',padx=5,fill='x',expand=True); self.combo.bind('<<ComboboxSelected>>',lambda e:self.select_window()); self.add(line,'Найти окна',self.discover)
        line=ttk.Frame(header); line.pack(fill='x'); ttk.Label(line,text='Получатель кликов:').pack(side='left'); self.child_combo=ttk.Combobox(line,textvariable=self.child,state='readonly',width=44); self.child_combo.pack(side='left',padx=5); self.add(line,'Тест выбранного пикселя',self.test_click)
        line=ttk.Frame(header); line.pack(fill='x',pady=5); self.add(line,'Камера / настройка',lambda:self.start('camera')); self.add(line,'FPS Rust',lambda:self.start('diagnostics')); self.add(line,'Проверка Rust',lambda:self.start('preview')); self.add(line,'Автопокупка',lambda:self.start('live')); self.add(line,'TURBO ∞',lambda:self.start('turbo')); self.stop_btn=ttk.Button(line,text='СТОП',command=self.request_stop,state='disabled'); self.stop_btn.pack(side='left',padx=5); ttk.Label(header,textvariable=self.status).pack(anchor='w'); ttk.Label(header,textvariable=self.metrics_text).pack(anchor='w')
        panes=ttk.Panedwindow(root,orient='horizontal'); panes.pack(fill='both',expand=True,padx=10,pady=(0,8)); left=ttk.Frame(panes); right=ttk.Frame(panes,width=380); panes.add(left,weight=3); panes.add(right,weight=2)
        self.canvas=tk.Canvas(left,bg='#141820',highlightthickness=0); self.canvas.pack(fill='both',expand=True); self.canvas.bind('<Motion>',self.motion); self.canvas.bind('<Button-1>',self.pick); self.canvas.bind('<Configure>',lambda e:self.draw()); self.canvas.bind('<Leave>',lambda e:None)
        line=ttk.Frame(left); line.pack(fill='x',pady=4); ttk.Checkbutton(line,text='Заморозить кадр',variable=self.freeze,command=self.freeze_change).pack(side='left'); ttk.Label(line,text='Клик по превью выбирает пиксель (не нажимает в игре)').pack(side='left',padx=5)
        self.logbox=tk.Text(left,height=6,wrap='word',state='disabled',font=('Consolas',9)); self.logbox.pack(fill='x');
        picker=ttk.LabelFrame(right,text='Пипетка / увеличение',padding=7); picker.pack(fill='x'); row=ttk.Frame(picker); row.pack(fill='x'); self.zoom_canvas=tk.Canvas(row,width=180,height=180,bg='#20252d',highlightthickness=0); self.zoom_canvas.pack(side='left'); self.zoom_canvas.bind('<Button-1>',self.zoom_pick)
        controls=ttk.Frame(row); controls.pack(side='left',fill='both',expand=True,padx=7); ttk.Label(controls,textvariable=self.pixel,wraplength=200,justify='left').pack(anchor='w'); self.swatch=tk.Label(controls,bg='#000000',width=16,height=2,relief='solid',bd=1); self.swatch.pack(anchor='w',pady=4); ttk.Label(controls,text='Масштаб пикселей').pack(anchor='w'); ttk.Scale(controls,from_=8,to=28,variable=self.zoom,command=lambda _:self.draw_zoom()).pack(fill='x'); ttk.Label(controls,text='Клик в зуме — точный выбор',wraplength=170).pack(anchor='w')
        ttk.Label(picker,textvariable=self.selected_text,wraplength=350).pack(anchor='w',pady=4); line=ttk.Frame(picker); line.pack(fill='x'); ttk.Button(line,text='Копировать XY',command=lambda:self.clip('xy')).pack(side='left'); ttk.Button(line,text='RGB int',command=lambda:self.clip('int')).pack(side='left',padx=3); ttk.Button(line,text='HEX',command=lambda:self.clip('hex')).pack(side='left')
        ttk.Combobox(picker,textvariable=self.target,values=list(LABELS),state='readonly').pack(fill='x',pady=3); self.target_label=ttk.Label(picker,text=LABELS['top']); self.target_label.pack(anchor='w'); self.target.trace_add('write',lambda *_:self.target_label.configure(text=LABELS.get(self.target.get(),'')))
        row=ttk.Frame(picker); row.pack(fill='x',pady=4); ttk.Button(row,text='Записать XY',command=lambda:self.apply(False)).pack(side='left'); ttk.Button(row,text='XY + цвет',command=lambda:self.apply(True)).pack(side='left',padx=3); ttk.Button(row,text='Только цвет',command=lambda:self.apply(True,True)).pack(side='left')
        settings=ttk.LabelFrame(right,text='Координаты и параметры (null = выкл.)',padding=5); settings.pack(fill='both',expand=True,pady=5); sc=tk.Canvas(settings,highlightthickness=0,height=150); sb=ttk.Scrollbar(settings,orient='vertical',command=sc.yview); sc.configure(yscrollcommand=sb.set); sb.pack(side='right',fill='y'); sc.pack(side='left',fill='both',expand=True); inner=ttk.Frame(sc); wid=sc.create_window((0,0),window=inner,anchor='nw'); inner.bind('<Configure>',lambda e:sc.configure(scrollregion=sc.bbox('all'))); sc.bind('<Configure>',lambda e:sc.itemconfigure(wid,width=e.width)); inner.columnconfigure(1,weight=1)
        for i,(key,label) in enumerate(list((k, LABELS[k]) for k in b.POINTS+b.CHECK_POINTS)+list(PARAMS.items())):
            ttk.Label(inner,text=f'{key}\n{label}',font=('Segoe UI',9)).grid(row=i,column=0,sticky='w',padx=3,pady=2); var=tk.StringVar(value=self.encode(self.c[key])); self.fields[key]=var; ttk.Entry(inner,textvariable=var,width=15).grid(row=i,column=1,sticky='ew',padx=4)
        ttk.Button(right,text='Сохранить config.json',command=self.save).pack(fill='x')
    def add(self,parent,text,cmd):
        w=ttk.Button(parent,text=text,command=cmd); w.pack(side='left',padx=3); self.buttons.append(w)
    def clear_frame(self):
        self.calibrated_shape=None; self.display=None; self.latest=None; self.geometry=None; self.selected=None; self.hover=None; self.canvas.delete('all'); self.zoom_canvas.delete('all'); self.selected_text.set('Пиксель не выбран'); self.pixel.set('Наведите на изображение'); self.swatch.configure(bg='#000000')
    def select_window(self):
        self.clear_frame(); self.child.set('Auto (окно под точкой)')
        try:self.child_combo['values']=wt.child_windows(wt.handle(self.serial.get()))
        except Exception as e:self.log(str(e))
    def discover(self):
        self.clear_frame(); self.serial.set(''); self.combo['values']=[]; self.child_combo['values']=[]
        try:
            val=b.windows(); self.combo['values']=val; self.status.set(f'Окон LDPlayer: {len(val)}')
            if len(val)==1:self.serial.set(val[0]); self.select_window()
            if not val:self.log('Не найдено окно LDPlayer. Запустите эмулятор и проверьте уровень прав.')
        except Exception as e:self.log(str(e))
    def test_click(self):
        if self.worker and self.worker.is_alive():return
        if self.selected is None or self.display is None:
            messagebox.showinfo('Тест','Запустите камеру, выберите безопасную точку (не покупку), затем нажмите СТОП.');return
        x,y,_=self.selected
        if messagebox.askyesno('Тест клика',f'Один фоновый клик ({x}, {y}) в выбранном окне. Убедитесь, что это безопасная кнопка, а не покупка. Продолжить?'):
            self.test_point=(x,y); self.test_shape=self.display.shape; self.start('test')
    def busy(self,state):
        for x in self.buttons:x.configure(state='disabled' if state else 'normal')
        self.combo.configure(state='disabled' if state else 'readonly'); self.child_combo.configure(state='disabled' if state else 'readonly')
    @staticmethod
    def encode(value):return ', '.join(map(str,value)) if isinstance(value,list) else 'null' if value is None else str(value)
    def config(self):
        out=copy.deepcopy(self.c)
        for k,v in self.fields.items():
            val=v.get().strip()
            if k in b.POINTS+b.CHECK_POINTS:out[k]=None if k in b.CHECK_POINTS and val.lower()=='null' else [int(x.strip()) for x in val.split(',')]
            else:out[k]=None if val.lower()=='null' else int(val,16) if val.lower().startswith('0x') else int(val)
        return out
    def save(self):
        try:
            c=self.config()
            if self.display is not None:b.validate(c,self.display.shape)
            CFG.write_text(json.dumps(c,indent=2,ensure_ascii=False)+'\n',encoding='utf-8'); self.c=c; self.log('Настройки сохранены')
        except Exception as e:messagebox.showerror('Настройки',str(e))
    def start(self,mode):
        if self.worker and self.worker.is_alive():return
        try:
            c=self.config() if mode not in ('camera','test') else copy.deepcopy(self.c)
            calibrated_shape=self.display.shape if self.display is not None else self.calibrated_shape
            if mode=='turbo':
                c.update(b.TURBO); c['max_attempts']=0; mode='live'
            win=NativeWindow(self.serial.get(),self.child.get(),c) if mode in ('live','preview','diagnostics') else b.Window(self.serial.get(),self.child.get())
            if mode=='live':
                turbo=c.get('fast_mode',1)==2
                if not turbo and c['confirm_color'] is None:raise ValueError('Выберите цвет кнопки подтверждения в пипетке')
                warning=' TURBO нажимает подтверждение вслепую, возможна ошибочная покупка или пропуск.' if turbo else ''
                limit=f'До {c["max_attempts"]} попыток' if c['max_attempts'] else 'Непрерывно до СТОП, без лимита попыток'
                if not messagebox.askyesno('Реальные покупки',f'Выбран {win.serial}. {limit}. Цена не проверяется!{warning} Продолжить?'):return
        except Exception as e:messagebox.showerror('Запуск',str(e));return
        self.active_win=win; self.metrics_time=time.perf_counter(); self.metrics_text.set("FPS: измерение…"); self.mode=mode; self.freeze.set(False); self.hover=None; self.display=None; self.latest=None; self.geometry=None; self.canvas.delete('all'); self.zoom_canvas.delete('all'); self.pixel.set('Наведите на изображение'); self.swatch.configure(bg='#000000'); self.stop=threading.Event(); self.busy(True); self.stop_btn.configure(state='normal'); self.status.set('Подключение…'); self.pending=None; self.selected=None; self.selected_text.set('Пиксель не выбран')
        def publish(f,rows,ms):
            with self.lock:self.pending=(f,rows,ms)
        def work():
            try:
                with win:
                    if mode=='test':
                        f=win.frame(self.stop)
                        if f.shape!=self.test_shape:raise RuntimeError('Размер кадра изменился: настройте координаты снова')
                        result=win.tap(self.test_point,self.stop); self.events.put(('log','Сообщения отправлены '+result+'; проверьте реакцию LDPlayer вручную.'))
                    else:b.loop(win,c,mode,self.stop,publish,lambda msg:self.events.put(('log',msg)), expected_shape=calibrated_shape if mode=='live' else None)
            except InterruptedError:self.events.put(('log','Остановлено пользователем.'))
            except Exception as e:self.events.put(('error',str(e)))
            finally:self.events.put(('done',None))
        self.worker=threading.Thread(target=work,daemon=True); self.worker.start()
    def request_stop(self):self.stop.set(); self.status.set('Остановка…'); self.stop_btn.configure(state='disabled')
    def close(self):
        self.closing=True; self.request_stop()
        if not self.worker or not self.worker.is_alive():self.root.destroy()
    def log(self,msg):
        self.logbox.configure(state='normal'); self.logbox.insert('end',time.strftime('%H:%M:%S ')+msg+'\n'); self.logbox.see('end'); lines=int(self.logbox.index('end-1c').split('.')[0]);
        if lines>2000:self.logbox.delete('1.0',f'{lines-1500}.0')
        self.logbox.configure(state='disabled')
    def poll(self):
        try:
            for _ in range(100):
                kind,val=self.events.get_nowait()
                if kind=='log':self.log(val)
                elif kind=='error':self.log('Ошибка: '+val); self.status.set('Ошибка: см. журнал')
                elif kind=='done':
                    self.busy(False); self.stop_btn.configure(state='disabled'); self.mode=None; self.active_win=None; self.status.set('Остановлено — см. журнал')
        except queue.Empty:pass
        with self.lock:item=self.pending; self.pending=None
        if item:
            f,rows,ms=item; self.rows=rows
            if isinstance(f,RoiFrame):
                self.canvas.delete('all'); self.canvas.create_text(12,12,anchor='nw',fill='white',text='Rust ROI: полный кадр не копируется.\nДля пипетки остановите цикл и включите Камера / настройка.'); self.geometry=None
            else:
                self.latest=f; self.calibrated_shape=f.shape
                if not self.freeze.get():self.display=f; self.draw()
            if self.mode and not self.stop.is_set():
                hits=', '.join(str(i+1) for i,n,col,yes in rows if yes) or '—'; self.status.set(f'{self.mode} | {f.shape[1]}×{f.shape[0]} | кадр WGC {ms:.1f} мс | кандидаты: {hits}')
        if self.active_win is not None and time.perf_counter()-self.metrics_time>=1:
            self.metrics_time=time.perf_counter()
            cap,valid,read,skip,prep,age=self.active_win.metrics()
            age_text='—' if age is None else f'{age:.0f} мс'
            self.metrics_text.set(f'{"Rust ROI" if getattr(self.active_win,"native",False) else "WGC"} {cap:.1f} FPS | корректные {valid:.1f} | получено циклом {read:.1f} | пропуск {skip:.1f}/с | подготовка {prep:.2f} мс | с последнего кадра {age_text}')
        if self.closing and (not self.worker or not self.worker.is_alive()):self.root.destroy();return
        self.root.after(50,self.poll)
    def freeze_change(self):
        if not self.freeze.get() and self.latest is not None:self.display=self.latest;self.draw()
    def draw(self):
        if self.display is None:return
        f=self.display; h,w=f.shape[:2]; cw,ch=self.canvas.winfo_width(),self.canvas.winfo_height(); scale=min(cw/w,ch/h); dw,dh=max(1,int(w*scale)),max(1,int(h*scale)); ox,oy=(cw-dw)//2,(ch-dh)//2; self.geometry=(ox,oy,dw,dh,w,h)
        pic=Image.fromarray(cv2.cvtColor(f,cv2.COLOR_BGR2RGB)).resize((dw,dh),Image.Resampling.BILINEAR); self.photo=ImageTk.PhotoImage(pic); self.canvas.delete('all'); self.canvas.create_image(ox,oy,anchor='nw',image=self.photo)
        if self.selected:
            x,y,_=self.selected; cx=ox+(x+.5)*dw/w; cy=oy+(y+.5)*dh/h; self.canvas.create_line(cx-10,cy,cx+10,cy,fill='#ffdd57'); self.canvas.create_line(cx,cy-10,cx,cy+10,fill='#ffdd57')
        self.draw_zoom()
    def coord(self,e):
        if not self.geometry:return None
        ox,oy,dw,dh,w,h=self.geometry
        if ox<=e.x<ox+dw and oy<=e.y<oy+dh:return min(w-1,int((e.x-ox)*w/dw)),min(h-1,int((e.y-oy)*h/dh))
    def motion(self,e):
        p=self.coord(e)
        if p:self.hover=p; self.draw_zoom()
    def pick(self,e):
        p=self.coord(e)
        if p:self.hover=p; self.choose(*p); self.draw()
    def draw_zoom(self):
        if self.display is None or self.hover is None:return
        x,y=self.hover; f=self.display; h,w=f.shape[:2]
        if not(0<=x<w and 0<=y<h):return
        col=b.rgb(f,x,y); self.pixel.set(f'X: {x}   Y: {y}\nRGB: {col}\n#{col:06X}'); self.swatch.configure(bg=f'#{col:06x}')
        z=max(8,int(self.zoom.get())); n=max(3,((180//z-1)//2)*2+1); r=n//2; size=n*z; off=(180-size)//2; self.zoom_geometry=(x,y,r,z,off); self.zoom_canvas.delete('all')
        for j in range(n):
            for i in range(n):
                xx,yy=x+i-r,y+j-r; color=f'#{b.rgb(f,xx,yy):06x}' if 0<=xx<w and 0<=yy<h else '#20252d'; self.zoom_canvas.create_rectangle(off+i*z,off+j*z,off+(i+1)*z,off+(j+1)*z,fill=color,outline='#555555',width=1)
        a=off+r*z; self.zoom_canvas.create_rectangle(a,a,a+z,a+z,outline='white',width=2); self.zoom_canvas.create_rectangle(a+2,a+2,a+z-2,a+z-2,outline='black')
    def zoom_pick(self,e):
        if not hasattr(self,'zoom_geometry') or self.display is None:return
        x,y,r,z,off=self.zoom_geometry; i,j=(e.x-off)//z,(e.y-off)//z
        if 0<=i<=2*r and 0<=j<=2*r:
            xx,yy=x+i-r,y+j-r; h,w=self.display.shape[:2]
            if 0<=xx<w and 0<=yy<h:self.choose(xx,yy);self.draw()
    def choose(self,x,y):
        col=b.rgb(self.display,x,y); self.selected=(x,y,col); self.selected_text.set(f'Выбрано: ({x}, {y})  |  {col}  |  #{col:06X}')
    def clip(self,kind):
        if self.selected is None:return
        x,y,col=self.selected; val={'xy':f'{x}, {y}','int':str(col),'hex':f'#{col:06X}'}[kind]; self.root.clipboard_clear();self.root.clipboard_append(val)
    def apply(self,with_color,only_color=False):
        if self.selected is None:return
        x,y,col=self.selected; key=self.target.get()
        try:
            if key=='slot_height':
                if only_color:raise ValueError('Для шага нужен XY')
                step=y-int(self.fields['buy'].get().split(',')[1]);
                if step<=0:raise ValueError('Выберите кнопку Купить второго лота, ниже первой')
                self.fields[key].set(str(step))
            else:
                base=key[:-6] if key in b.CHECK_POINTS else key
                if with_color and base not in b.COLOR_KEYS:raise ValueError('Для этой точки цвет не нужен')
                if not only_color:self.fields[key].set(f'{x}, {y}')
                if with_color:
                    self.fields[b.COLOR_KEYS[base]].set(str(col))
                    if not only_color and key==base:self.fields[base+'_check'].set(f'{x}, {y}')
                    if base=='buy':self.log('buy_color_max — порог, а не точное совпадение; при необходимости увеличьте его')
            self.log(f'{key}: значение записано в поля; сохраните настройки')
        except Exception as e:messagebox.showerror('Пипетка',str(e))

if __name__=='__main__':
    wt.enable_dpi(); root=tk.Tk(); App(root); root.mainloop()
