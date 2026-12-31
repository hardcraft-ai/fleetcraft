# Research

Papers on the questions FleetCraft has to answer, looked up on 31 December 2026, and what follows from them. It is a first
round, not a full review. Papers marked *abstract* were not read further than that.

## Is it dead, or did nobody hear it?

- **Durbin** ([Enayet and Heidemann 2024](https://arxiv.org/abs/2411.17958), *abstract and [poster](https://arxiv.org/abs/2209.13767)*) finds
  internet outages from traffic that stops. It learns the parameters of each network from its history instead of using the same for
  all, and settles for a slower answer where traffic is sparse.
  **Taken:** each sensor's own gaps decide how long a silence is normal for it, and a poor link gets a slower answer.
- **Trinocular** ([Quan, Heidemann and Pradkin 2013](https://ant.isi.edu/~johnh/PAPERS/Quan13c.pdf), *abstract*) decides with Bayesian
  inference how many probes are needed before a network is called down.
  **For later:** asking a hub or a sensor that can be asked, before a person is sent.
- **DaRe** ([Marcelis and others 2022](https://doi.org/10.1109/tmc.2020.3016654), *search summary only*) measured LoRaWAN losses that come in runs even when the device stands still.
  **Taken:** the simulator can now lose transmissions in runs. That broke the first rule at once ([figures](simulator.md)).
- **City-scale LoRaWAN** ([Liu and others 2020](https://dl.ifip.org/db/conf/networking/networking2020/1570631586.pdf)): over 66 000 devices in
  Shanghai for eight months. Most devices lose 0 to 10 %, a few over 90 %. About 4 % had sent nothing for more than three days, and
  the authors counted those as faulty.
  **Follows:** 2 to 10 % loss is a fair range for the simulator, and a few links will always be hopeless. They should be shown as a
  poor installation, not as repeated alarms.
- **Sympathy** ([Ramanathan and others 2005](https://escholarship.org/uc/item/12v1c6v7), *abstract*) and **PAD** ([Liu and others 2008](https://www.doi.org/10.1145/1460412.1460424), *abstract*)
  look for the cause of missing data in sensor networks: the node, the path or the sink. Sympathy reports the cause so that
  there are fewer notices, and describes the trade between a quick and a correct one.
- **φ accrual failure detector** ([Hayashibara and others 2004](https://dspace.jaist.ac.jp/dspace/handle/10119/4784), *abstract*) gives a level of suspicion instead of alive or
  dead, and each user picks a limit.
  **For later:** the probability is already reckoned. It could be shown, and a smoke detector could have another limit than a
  thermometer.

No paper was found that weighs a sensor's silence by which hubs were listening. That does not mean that there is none.

## What breaks in the field

- **Residential sensing** ([Hnat and others 2011](https://www.cs.virginia.edu/~stankovic/psfiles/hnat11hitchhikers.pdf)): over 1200 sensors in more than 20 homes. In the
  four homes analysed, sensor-days lost by cause: a whole subsystem 9780, the gateway 5590, a plug pulled out 1018, a dead battery
  636, the radio link 532. Mains-powered sensors were 2.3 times more likely to lose power than battery-powered ones. In two homes, 40
  mains-powered sensors took about two dozen service calls in three months, over 100 battery-powered ones 3 or 4.
  **Follows:** the cause is mostly above the sensor, so alarms by cause are right. "Pulled out of the wall" needs to be a cause of its
  own in visits. Batteries of the same age are changed on one visit. The paper also tells to take photographs and mark every place on a
  floor plan before installing.

## Alarms

- **Anti-patterns of alerts** ([Yang and others 2022](https://arxiv.org/abs/2204.09670)): over 4 million alerts in a cloud in two years and interviews with 18
  engineers. Unclear name, misleading severity, outdated rule, alerts that come and go; and together, repeating and cascading
  ones.
  **Follows:** a checklist for alarm rules. Cascades are handled, those that come and go are not yet.

## Visits

- **Remote trap monitoring** ([Martin 2021](https://doi.org/10.1007/s10530-021-02713-2)): 112 devices on cage traps for 47 116 trap nights. Visits fell by 98 % against
  daily checks. All 345 closed doors were reported. About 9 % of alarms were false, under 5 % at the end, after the device was moved to a better place on the
  trap. A heartbeat every 12 hours went missing 158 times, and each time somebody was sent.
  **Follows:** 158 visits for a missing heartbeat against 378 alarms: silence is a cost of its own, and worth judging well. An alarm needs
  a first responder, a deputy and an acknowledgement, or it is not answered.
- **Travelling maintainer with alerts** ([da Costa and others 2022](https://arxiv.org/abs/2105.15119), *abstract and introduction*): where to send the few people there are, when alerts are
  uncertain. Ranking by urgency, distance and money at risk is one of the methods compared; learned policies cost least in larger networks.
  **Follows:** begin with a ranking that a person can read.
- **Net present cost** ([Dorling and others 2015](https://arxiv.org/abs/1508.01975)): how many visits a network should get in its life. The dearer the visit, the fewer and larger they should be.
  **Follows:** the price of a visit has to be in the model before it can propose a battery change.

## SIMs that roam

- **Where Things Roam** ([Lutu and others 2020](https://arxiv.org/abs/2007.13708)): one global platform for 11 days. 40 % of the devices
  with SIMs of its Spanish operator had only failed 4G signalling, and for 20 % of those that used several networks the network changed at least once a day. The
  heaviest sent 130 000 signalling messages, against a mean of 267.
  **Follows:** attempts to attach, failures and changes of network belong on the SIM's card, not only its data.
- **Regional breakouts** ([Vomhoff and others 2024](https://dl.ifip.org/db/conf/tma/tma2024/tma2024-final36.pdf), *abstract*): delays of 530 000 roaming devices, all roaming all the time, and a public data set.

## Not found

- Failure rates of updates in a large real fleet. What is published comes from sellers or from small tests.
- What the work of keeping a fleet costs, measured.

A public and honest record of these two from real use would be new.
