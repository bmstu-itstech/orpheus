-- Unsupervised section model: fit four timbre/energy centroids to this track,
-- then score recurrence across separated runs and local low-end contrast.
-- These are relative salience scores, not calibrated class probabilities.
sd.register_track_analyzer(function(x)
    local n = #x
    local centres, labels, visits = {}, {}, {}
    local k = math.min(n, 4)
    for j=1,k do centres[j]={table.unpack(x[1+math.floor((j-.5)*n/k)])} end
    for pass=1,7 do
        local sums, counts = {}, {}
        for j=1,k do sums[j]=table.create(6,0); counts[j]=0 end
        for i,v in ipairs(x) do
            local best, which = math.huge, 1
            for j,c in ipairs(centres) do
                local d=0
                for b=1,6 do d+=(v[b]-c[b])^2 end
                if d<best then best=d; which=j end
            end
            labels[i]=which; counts[which]+=1
            for b=1,6 do sums[which][b]+=v[b] end
        end
        for j=1,k do
            if counts[j]>0 then for b=1,6 do centres[j][b]=sums[j][b]/counts[j] end end
        end
    end
    -- Require sustained sections; don't count one-bin flicker as a repeated chorus.
    local runs, i = {},1
    while i<=n do
        local first,j=i,labels[i]
        repeat i+=1 until i>n or labels[i]~=j
        if i-first>=3 then
            if not visits[j] or first-visits[j]>=4 then runs[j]=(runs[j] or 0)+1 end
            visits[j]=i-1
        end
    end
    local out={}
    for i,v in ipairs(x) do
        local energy=(v[1]+v[2]+v[3]+v[4]+v[5]+v[6])/6
        local bass=(v[1]+v[2])/2
        local before, count=0,0
        for t=math.max(1,i-5),i-1 do before+=(x[t][1]+x[t][2])/2; count+=1 end
        local jump=count>0 and math.max(0,bass-before/count) or 0
        local support=0
        for t=math.max(1,i-2),math.min(n,i+2) do if labels[t]==labels[i] then support+=1 end end
        local recurrence=math.min(1,math.max(0,(runs[labels[i]] or 0)-1)/2)
        local hook=energy*(0.2+0.8*recurrence)*support/5
        local drop=math.min(1,2.4*jump)*math.sqrt(energy)
        out[i]={math.round(255*drop), math.round(255*hook)}
    end
    return out
end)
