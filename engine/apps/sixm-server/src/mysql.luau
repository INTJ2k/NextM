-- Server compatibility names, no external resource or service.
local api, holder = {Async={},Sync={}}, {}
local function ready(f)
    assert(type(f)=="function","expected callback")
    CreateThread(f)
end
-- There is no connection to wait for: await goes on at once.
api.ready=setmetatable({await=function(f) return f and f() or true end},
    {__call=function(_,f) ready(f) end})
-- oxmysql runs each callback in its own thread, so a callback may await
-- another query or Wait. CreateThreadNow keeps it running at once.
local function threaded(cb)
    local now=Citizen and Citizen.CreateThreadNow
    if type(cb)~="function" or not now then return cb end
    return function(...)
        local args=table.pack(...)
        now(function() cb(table.unpack(args,1,args.n)) end)
    end
end
-- oxmysql's await raises a query's error where it was called, as its
-- lib/MySQL.lua rejects the promise it awaits (esx_lib and esx_multicharacter
-- `pcall` it to tell a failed ALTER or CREATE INDEX); a transaction's gives
-- false.
local function awaited(name,v,e)
    if e==nil then return v end
    if name=="transaction" then return false end
    error(e,0)
end
local function dispatch(fn,await,sql,params,cb,name)
    if await then return awaited(name,fn.await(sql,params)) end
    fn(sql,params,cb or function(_,e) if e then print(e) end end)
end
local function wrap(name,op)
    local fn=db["mysql_"..op]
    local function go(wait,sql,p,cb)
        if type(p)=="function" then cb,p=p,nil end
        if not wait then cb=threaded(cb) end
        if name=="transaction" and type(sql)=="table" then
            local list={}
            for i,s in pairs(sql) do
                if type(s)=="string" and type(p)=="table" then
                    s={query=s,values=p}
                elseif type(s)=="table" and s.parameters~=nil then
                    -- oxmysql's other name for the values, the first it looks at.
                    s={query=s.query,values=s.parameters}
                end
                list[i]=s
            end
            sql,p=list,if type(p)=="table" then nil else p
        end
        if (name=="rawExecute" or name=="prepare") and type(p)=="table" and type(p[1])=="table" then
            if #p>64 or not next(p) then
                print("database: invalid parameter batches", if type(sql)=="string" then string.sub(sql,1,80) else "")
                if type(cb)=="function" then cb(nil,"invalid parameter batches") end
                return nil,"invalid parameter batches"
            end
            local result={}
            if wait then
                for i=1,#p do
                    result[i]=awaited(name,fn.await(sql,p[i]))
                end
                return result
            end
            local function issue(i)
                if i>#p then if cb then cb(result) end; return end
                fn(sql,p[i],function(v,e)
                    if e then if cb then cb(nil,e) end; return end
                    result[i]=v
                    issue(i+1)
                end)
            end
            issue(1)
            return
        end
        return dispatch(fn,wait,sql,p,cb,name)
    end
    api[name]=setmetatable({await=function(...) return go(true,...) end},
        {__call=function(_,...) return go(false,...) end})
    holder[name]=function(_,...) return go(false,...) end
    holder[name.."_async"]=function(_,...) return go(true,...) end
    holder[name.."Sync"]=holder[name.."_async"]
end
for name,op in {execute="query",fetch="query",query="query",single="one",scalar="scalar",insert="insert",update="run",prepare="prepare",rawExecute="rawExecute",transaction="transaction"} do
    wrap(name,op)
end
for alias,name in {fetchAll="query",fetchScalar="scalar",fetchSingle="single",execute="update",insert="insert",prepare="prepare",transaction="transaction"} do
    api.Async[alias]=api[name]
    api.Sync[alias]=api[name].await
end
MySQL=api
if exports then rawset(exports,"oxmysql",holder) end
