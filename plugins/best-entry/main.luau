-- Score clean onsets followed by sustained full-band energy, independently
-- of the chorus classifier. Silence has no recommended entry.
sd.register_track_analyzer(function(x)
    local power, out = {}, {}
    for i,v in ipairs(x) do
        power[i]=(v[1]+v[2]+v[3]+v[4]+v[5]+v[6])/6
        out[i]={0,0,0}
    end
    local best, entry = 0, nil
    for i,p in ipairs(power) do
        local n=math.min(4,#x-i+1)
        local sustained=0
        for j=i,i+n-1 do sustained+=power[j]/n end
        local attack=math.max(0,p-(power[i-1] or 0))
        local score=(.4*p+.4*sustained+.2*attack)*n/math.min(4,#x)
        if p>.025 and score>best+.002 then best,entry=score,i end
    end
    if entry then out[entry][3]=1 end
    return out
end)
