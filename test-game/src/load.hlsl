RWTexture2D<float4> target : register(u0);

[numthreads(8, 8, 1)]
void main(uint3 id : SV_DispatchThreadID)
{
    float value = id.x + id.y * 0.001;
    for (uint i = 0; i < 2000; i++)
        value = sin(value) * 1.7 + cos(value * 0.3);
    target[id.xy] = value;
}
